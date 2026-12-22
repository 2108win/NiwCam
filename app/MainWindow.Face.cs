using System;
using System.IO;
using NiwCam.Native;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;

namespace NiwCam;

// "Khuôn mặt" (inspector): a mask that follows each face (hidden under a blur or tiles, or one of the
// pictures in Assets\Masks), and smoother skin. For cameras only, like "Nền".
public sealed partial class MainWindow
{
    // Drawn by tools\make_effect_art.py: the file's name, the tile's name, the tooltip.
    private static readonly (string File, string Name, string Tip)[] FaceMasks =
    [
        ("sunglasses", "Kính râm", "Đeo kính râm"),
        ("round-glasses", "Kính tròn", "Đeo kính gọng tròn"),
        ("cat", "Mèo", "Tai, mũi và ria mèo"),
        ("bunny", "Thỏ", "Tai và mũi thỏ"),
        ("moustache", "Ria mép", "Gắn ria mép"),
        ("masquerade", "Dạ hội", "Mặt nạ dạ hội"),
        ("crown", "Vua", "Đội vương miện"),
        ("santa", "Noel", "Đội mũ Noel"),
        ("clown", "Mũi hề", "Mũi hề và má hồng"),
    ];

    private const string FaceBlur = "blur", FaceMosaic = "mosaic"; // the other names are files
    private bool HidesFaces => _settings.FaceMask is FaceBlur or FaceMosaic;

    private void LoadFaceIntoUi()
    {
        FaceMaskPanel.Visibility = Engine.HasFaceMask ? Visibility.Visible : Visibility.Collapsed;
        BuildFaceTiles();
        SkinSlider.Value = _settings.SkinSmoothing;
        Engine.cs_set_smoothing(_settings.SkinSmoothing);
        ShowFace();
        PushFaceMask();
    }

    private void BuildFaceTiles()
    {
        AddTile(FaceTiles, "", "Tắt", "Không đeo mặt nạ", TileIcon(Icons.Dismiss), FaceTile_Click);
        AddTile(FaceTiles, FaceBlur, "Làm mờ", "Che mọi khuôn mặt bằng vết mờ", TileIcon(Icons.Blur), FaceTile_Click);
        AddTile(FaceTiles, FaceMosaic, "Ô vuông", "Che mọi khuôn mặt bằng ô vuông", TileMosaic(), FaceTile_Click);
        foreach (var (file, name, tip) in FaceMasks)
            if (File.Exists(MaskPath(file)))
                AddTile(FaceTiles, file, name, tip, TilePicture(Asset("Masks", file + ".thumb.png"), Stretch.Uniform), FaceTile_Click);
    }

    private static string MaskPath(string file) => Asset("Masks", file + ".png");

    private void PushFaceMask()
    {
        string mask = _settings.FaceMask;
        Engine.SetFaceMask(mask switch
        {
            FaceBlur => 1,
            FaceMosaic => 2,
            _ => mask.Length > 0 && File.Exists(MaskPath(mask)) ? 3 : 0,
        }, mask.Length > 0 ? MaskPath(mask) : "");
    }

    private void ShowFace()
    {
        string mask = ShowTile(FaceTiles, _settings.FaceMask);
        FaceSummary.Text = (_settings.FaceMask.Length > 0, _settings.SkinSmoothing > 0) switch
        {
            (true, true) => $"{mask} · Mịn da",
            (true, false) => mask,
            (false, true) => "Mịn da",
            _ => "Tắt",
        };
        UpdateFaceHint();
        UpdateSkinHint();
    }

    private void FaceTile_Click(object sender, RoutedEventArgs e)
    {
        _settings.FaceMask = (string)((FrameworkElement)sender).Tag;
        _settings.Save();
        PushFaceMask();
        ShowFace();
    }

    // Every status tick while the section is visible: what the mask does now, and why not.
    private void UpdateFaceHint()
    {
        if (_settings.FaceMask.Length == 0)
        {
            FaceHint.Text = "Bám theo từng khuôn mặt, chạy trên máy tính, cho mọi camera.";
            return;
        }
        string state = Engine.FaceMaskFaces() switch
        {
            _ when !SourceIsCamera => "Chỉ cho camera: màn hình và cửa sổ giữ nguyên.",
            -2 when HidesFaces => "Máy này không tìm được khuôn mặt, nên cả hình bị che.",
            -2 => "Máy này không tìm được khuôn mặt.",
            -1 => "Bật khi có ứng dụng dùng camera hoặc cửa sổ này đang mở.",
            0 => "Chưa thấy khuôn mặt nào.",
            var n => HidesFaces ? $"Đang che {n} khuôn mặt." : $"Đang bám theo {n} khuôn mặt.",
        };
        FaceHint.Text = HidesFaces ? state + " Quay đi quá nhanh vẫn có thể lộ thoáng qua: cần kín hẳn thì tạm dừng hình." : state;
    }

    // "Làm mịn da": faces only.
    private void SkinSlider_ValueChanged(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (_loading) return;
        _settings.SkinSmoothing = (int)Math.Round(e.NewValue);
        _settings.Save();
        Engine.cs_set_smoothing(_settings.SkinSmoothing);
        ShowFace();
    }

    private void UpdateSkinHint()
    {
        SkinValue.Text = _settings.SkinSmoothing == 0 ? "Tắt" : _settings.SkinSmoothing.ToString();
        if (_settings.SkinSmoothing == 0)
        {
            SkinHint.Text = "Chỉ làm mịn vùng mặt, giữ nét mắt và viền.";
            return;
        }
        Engine.cs_get_background(out var state);
        SkinHint.Text = state.Faces switch
        {
            -2 => "Máy này thiếu bộ nhận khuôn mặt của Windows.",
            -1 => "Bật khi có ứng dụng dùng camera hoặc cửa sổ này đang mở.",
            0 => "Chưa thấy khuôn mặt nào.",
            1 => "Đang làm mịn 1 khuôn mặt.",
            _ => $"Đang làm mịn {state.Faces} khuôn mặt.",
        };
    }
}
