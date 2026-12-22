//! One ONNX model on a thread of its own, through Windows ML: hand it input tensors, look later
//! whether the outputs are there (or wait a little for them). Used by the person matte
//! ([`crate::matte_segmenter`]) and the face points ([`crate::face_tracker`]). No thread and no model
//! until the first job.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{Interface, HSTRING};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::AI::MachineLearning::{
    LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind,
    LearningModelSession, TensorFloat,
};

/// One input tensor.
pub struct Job {
    pub shape: [i64; 4],
    pub data: Vec<f32>,
}

/// The output tensors of one job, in the model's order.
pub type Outputs = Vec<Vec<f32>>;

const MAX_ERRORS: u32 = 10;

struct State {
    quit: bool,
    jobs: Option<Vec<Job>>,
    busy: bool,
    result: Option<Vec<Outputs>>,
}

struct Shared {
    model: String,
    state: Mutex<State>,
    wake: Condvar,
    done: Condvar,
    unsupported: AtomicBool,
    gave_up: AtomicBool,
    infer_ms: AtomicU64, // f64 bits
}

pub struct Runner {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for Runner {
    fn drop(&mut self) {
        lock(&self.shared.state).quit = true;
        self.shared.wake.notify_all();
        if let Some(h) = lock(&self.thread).take() {
            let _ = h.join();
        }
    }
}

impl Runner {
    pub fn new(model: &str) -> Runner {
        Runner {
            shared: Arc::new(Shared {
                model: model.to_owned(),
                state: Mutex::new(State {
                    quit: false,
                    jobs: None,
                    busy: false,
                    result: None,
                }),
                wake: Condvar::new(),
                done: Condvar::new(),
                unsupported: AtomicBool::new(false),
                gave_up: AtomicBool::new(false),
                infer_ms: AtomicU64::new(0),
            }),
            thread: Mutex::new(None),
        }
    }

    /// The last jobs are done and the model still works.
    pub fn ready(&self) -> bool {
        self.state() == 1 && !lock(&self.shared.state).busy
    }

    /// Hands the model its next jobs; an untaken result is dropped. Not while [`Self::ready`] is false.
    pub fn submit(&self, jobs: Vec<Job>) {
        let mut st = lock(&self.shared.state);
        if st.busy || jobs.is_empty() {
            return;
        }
        st.jobs = Some(jobs);
        st.busy = true;
        st.result = None;
        let mut thread = lock(&self.thread);
        if thread.is_none() {
            let shared = Arc::clone(&self.shared);
            match std::thread::Builder::new()
                .name("niwcam-winml".into())
                .spawn(move || worker(&shared))
            {
                Ok(h) => *thread = Some(h),
                Err(_) => st.busy = false,
            }
        }
        drop(st);
        self.shared.wake.notify_one();
    }

    /// Waits at most `ms` for the jobs under way.
    pub fn wait(&self, ms: f64) {
        let end = Instant::now() + Duration::from_secs_f64(ms.clamp(0.0, 100.0) / 1000.0);
        let mut st = lock(&self.shared.state);
        while st.busy {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            st = self
                .shared
                .done
                .wait_timeout(st, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// The outputs of the last jobs, once.
    pub fn take(&self) -> Option<Vec<Outputs>> {
        lock(&self.shared.state).result.take()
    }

    /// 1 works or not tried yet; 0 Windows ML or the model is missing; -1 it failed and gave up.
    pub fn state(&self) -> i32 {
        if self.shared.unsupported.load(Ordering::Relaxed) {
            0
        } else if self.shared.gave_up.load(Ordering::Relaxed) {
            -1
        } else {
            1
        }
    }

    /// How long the jobs of one [`Self::submit`] take (0 before the second one): a
    /// shorter time is believed at once, a longer one slowly.
    pub fn infer_ms(&self) -> f64 {
        f64::from_bits(self.shared.infer_ms.load(Ordering::Relaxed))
    }
}

struct Model {
    session: LearningModelSession,
    input: HSTRING,
    outputs: Vec<HSTRING>,
}

fn load(path: &str) -> windows::core::Result<Model> {
    let model = LearningModel::LoadFromFilePath(&HSTRING::from(path))?;
    let input = model.InputFeatures()?.GetAt(0)?.Name()?;
    let mut outputs = Vec::new();
    for f in model.OutputFeatures()? {
        outputs.push(f.Name()?);
    }
    // The GPU when it can run the model, else the CPU (about six times slower).
    let gpu = LearningModelDevice::Create(LearningModelDeviceKind::DirectXHighPerformance)
        .and_then(|d| LearningModelSession::CreateFromModelOnDevice(&model, &d));
    let session = match gpu {
        Ok(s) => s,
        Err(_) => {
            let cpu = LearningModelDevice::Create(LearningModelDeviceKind::Cpu)?;
            LearningModelSession::CreateFromModelOnDevice(&model, &cpu)?
        }
    };
    Ok(Model {
        session,
        input,
        outputs,
    })
}

fn run(model: &Model, job: &Job) -> windows::core::Result<Outputs> {
    let binding = LearningModelBinding::CreateFromSession(&model.session)?;
    let shape: windows_collections::IIterable<i64> = job.shape.to_vec().into();
    binding.Bind(
        &model.input,
        &TensorFloat::CreateFromArray(&shape, &job.data)?,
    )?;
    let result = model
        .session
        .Evaluate(&binding, &HSTRING::new())?
        .Outputs()?;
    model
        .outputs
        .iter()
        .map(|name| {
            let view = result
                .Lookup(name)?
                .cast::<TensorFloat>()?
                .GetAsVectorView()?;
            let mut out = vec![0f32; view.Size()? as usize];
            view.GetMany(0, &mut out)?;
            Ok(out)
        })
        .collect()
}

fn worker(shared: &Shared) {
    // SAFETY: plain apartment initialisation of this thread, undone at its end when it worked.
    let apartment = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let model = apartment.then(|| load(&shared.model).ok()).flatten();
    if model.is_none() {
        // No Windows ML (Windows N), the model missing, or an operator it lacks.
        shared.unsupported.store(true, Ordering::Relaxed);
    }
    let (mut errors, mut runs) = (0, 0u32);
    loop {
        let jobs;
        {
            let mut st = lock(&shared.state);
            while !st.quit && st.jobs.is_none() {
                st = shared.wake.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.quit {
                break;
            }
            jobs = st.jobs.take().unwrap_or_default();
        }
        let t0 = Instant::now();
        let result = model.as_ref().and_then(|m| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                jobs.iter()
                    .map(|j| run(m, j))
                    .collect::<Result<Vec<_>, _>>()
            }))
            .ok()
            .and_then(|r| r.ok())
        });
        if result.is_some() {
            errors = 0;
            runs = runs.saturating_add(1);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let old = f64::from_bits(shared.infer_ms.load(Ordering::Relaxed));
            let new = if runs == 1 {
                0.0 // it compiled the model: says nothing about the next ones
            } else if old == 0.0 || ms < old {
                ms
            } else {
                old + (ms - old) * 0.1
            };
            shared.infer_ms.store(new.to_bits(), Ordering::Relaxed);
        } else {
            errors += 1;
            if errors >= MAX_ERRORS {
                shared.gave_up.store(true, Ordering::Relaxed);
            }
        }
        let mut st = lock(&shared.state);
        st.busy = false;
        st.result = result;
        drop(st);
        shared.done.notify_all();
    }
    drop(model);
    if apartment {
        // SAFETY: balances the successful RoInitialize above, on the same thread.
        unsafe { RoUninitialize() };
    }
}
