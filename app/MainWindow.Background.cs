using System;
using System.IO;
using System.Linq;
using NiwCam.Native;
using NiwCam.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.UI;

namespace NiwCam;

// "Nền" (inspector): the person stays sharp, the background is blurred, tiled, without colour, or
// replaced by a picture (ours in Assets\Backgrounds, or the person's own). Runs on this PC for any
// camera (webcam, Android, iPhone), never for a screen or a window, and only on frames that go
// somewhere (an app on the camera, the window open).
public sealed partial class MainWindow
{
    public const int BackgroundOff = 0, BackgroundBlur = 1, BackgroundImage = 2, BackgroundGray = 3, BackgroundMosaic = 4; // CS_BACKGROUND_*

    // Our own pictures, drawn by tools\make_effect_art.py: the file's name, the tile's name, the tooltip.
    private static readonly (string File, string Name, string Tip)[] BackgroundPresets =
    [
        ("green", "Xanh lá", "Phông xanh, để OBS hay ứng dụng khác tự tách nền"),
        ("white", "Trắng", "Phông trắng"),
        ("dark", "Xám", "Phông xám tối kiểu phòng chụp"),
        ("cream", "Kem", "Phông màu kem"),
        ("ocean", "Biển", "Chuyển màu xanh biển"),
        ("sunset", "Chiều", "Chuyển màu hoàng hôn"),
        ("violet", "Tím", "Chuyển màu tím"),
        ("night", "Đêm", "Ánh đèn đêm"),
        ("mountains", "Núi", "Dãy núi lúc bình minh"),
        ("room", "Phòng", "Phòng khách"),
        ("books", "Kệ sách", "Kệ sách"),
    ];

    private static string Asset(params string[] path) => Path.Combine([AppContext.BaseDirectory, "Assets", .. path]);
    private static string BackgroundModel => Asset("Models", "pphumanseg.onnx");
    private static string PresetPath(string file) => Asset("Backgrounds", file + ".jpg");
    private bool HasOwnBackground => File.Exists(_settings.BackgroundImage);

    // The tile of the current setting: "1", or "2:room" for one of our pictures.
    private string BackgroundTile => _settings.BackgroundMode == BackgroundImage && _settings.BackgroundPreset.Length > 0
        ? $"{BackgroundImage}:{_settings.BackgroundPreset}" : _settings.BackgroundMode.ToString();

    private void BuildBackgroundTiles()
    {
        AddTile(BackgroundTiles, "0", "Tắt", "Để nguyên nền", TileIcon(Icons.Dismiss), BackgroundTile_Click);
        AddTile(BackgroundTiles, "1", "Làm mờ", "Giữ người rõ nét, làm mờ phía sau", TileIcon(Icons.Blur), BackgroundTile_Click);
        if (Engine.HasFaceMask) // the Rust engine
        {
            AddTile(BackgroundTiles, "4", "Ô vuông", "Phía sau thành những ô vuông lớn", TileMosaic(), BackgroundTile_Click);
            AddTile(BackgroundTiles, "3", "Đen trắng", "Người giữ màu, phía sau đen trắng", TileGray(), BackgroundTile_Click);
        }
        foreach (var (file, name, tip) in BackgroundPresets)
            if (File.Exists(PresetPath(file)))
                AddTile(BackgroundTiles, "2:" + file, name, tip, TilePicture(PresetPath(file), Stretch.UniformToFill), BackgroundTile_Click);
        AddTile(BackgroundTiles, "2", "Ảnh riêng", "Thay phía sau bằng ảnh của bạn", TileIcon(Icons.Image), BackgroundTile_Click);
    }

    // ---- The tiles of a gallery ("Nền", "Mặt nạ"): four in a row, a small picture over a name ----

    private static void AddTile(Grid gallery, string id, string name, string tip, FrameworkElement picture, RoutedEventHandler click)
    {
        var styles = Application.Current.Resources;
        var tile = new ToggleButton
        {
            Tag = id,
            Style = (Style)styles["EffectTileStyle"],
            Content = new StackPanel
            {
                Children =
                {
                    new Border { Style = (Style)styles["EffectThumbStyle"], Child = picture },
                    new TextBlock { Text = name, Style = (Style)styles["PresetLabelStyle"] },
                },
            },
        };
        AutomationProperties.SetName(tile, tip);
        ToolTipService.SetToolTip(tile, tip);
        tile.Click += click;
        int n = gallery.Children.Count, columns = gallery.ColumnDefinitions.Count;
        if (n % columns == 0) gallery.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetRow(tile, n / columns);
        Grid.SetColumn(tile, n % columns);
        gallery.Children.Add(tile);
    }

    private static FontIcon TileIcon(string glyph) =>
        new() { Glyph = glyph, FontFamily = (FontFamily)Application.Current.Resources["IconFont"], FontSize = 16 };

    private static Image TilePicture(string path, Stretch stretch) =>
        new() { Source = new BitmapImage { DecodePixelWidth = 128, UriSource = new Uri(path) }, Stretch = stretch };

    private static Border TileGray() => new()
    {
        Background = new LinearGradientBrush
        {
            EndPoint = new Windows.Foundation.Point(1, 0),
            GradientStops = { new() { Color = Color.FromArgb(255, 0x3A, 0x3A, 0x3A), Offset = 0 }, new() { Color = Color.FromArgb(255, 0xD8, 0xD8, 0xD8), Offset = 1 } },
        },
    };

    private static Grid TileMosaic()
    {
        byte[] shades = [0x8E, 0xB4, 0x6B, 0xA2, 0x7C, 0xC4, 0xA8, 0x74, 0x96, 0x60, 0xBC, 0x86, 0x9C, 0x80, 0xAE, 0x68, 0x90, 0x78];
        var grid = new Grid();
        for (int c = 0; c < 6; c++) grid.ColumnDefinitions.Add(new ColumnDefinition());
        for (int r = 0; r < 3; r++) grid.RowDefinitions.Add(new RowDefinition());
        for (int i = 0; i < shades.Length; i++)
        {
            byte v = shades[i];
            var cell = new Border { Background = new SolidColorBrush(Color.FromArgb(255, v, (byte)(v + 8), (byte)(v + 20))) };
            Grid.SetRow(cell, i / 6);
            Grid.SetColumn(cell, i % 6);
            grid.Children.Add(cell);
        }
        return grid;
    }

    // Checks the tile of the setting (one clicked again stays on) and returns its name.
    private static string ShowTile(Grid gallery, string id)
    {
        string name = "";
        foreach (var tile in gallery.Children.OfType<ToggleButton>())
        {
            tile.IsChecked = (string)tile.Tag == id;
            if (tile.IsChecked == true) name = ((TextBlock)((StackPanel)tile.Content).Children[1]).Text;
        }
        return name;
    }

    // -------------------------------------------------------------------------------------------

    private void PushBackground()
    {
        int mode = _settings.BackgroundMode;
        string image = _settings.BackgroundPreset.Length > 0 ? PresetPath(_settings.BackgroundPreset) : _settings.BackgroundImage;
        if (mode == BackgroundImage && !File.Exists(image)) mode = BackgroundBlur;
        Engine.cs_set_background(mode, _settings.BackgroundStrength, image, BackgroundModel);
        Engine.SetBackgroundQuality(_settings.BackgroundQuality);
    }

    private void BackgroundQuality_Toggled(object sender, RoutedEventArgs e)
    {
        if (_loading) return;
        _settings.BackgroundQuality = BackgroundQualityToggle.IsOn;
        _settings.Save();
        Engine.SetBackgroundQuality(_settings.BackgroundQuality);
    }

    private void LoadBackgroundIntoUi()
    {
        BuildBackgroundTiles();
        BackgroundStrengthSlider.Value = _settings.BackgroundStrength;
        ShowBackgroundMode();
        PushBackground();
    }

    private void ShowBackgroundMode()
    {
        int mode = _settings.BackgroundMode;
        BackgroundSummary.Text = ShowTile(BackgroundTiles, BackgroundTile);
        BackgroundStrengthRow.Visibility = mode is BackgroundBlur or BackgroundMosaic ? Visibility.Visible : Visibility.Collapsed;
        BackgroundStrengthName.Text = mode == BackgroundMosaic ? "Cỡ ô" : "Độ mờ";
        AutomationProperties.SetName(BackgroundStrengthSlider, BackgroundStrengthName.Text);
        BackgroundQualityToggle.Visibility = mode == BackgroundOff ? Visibility.Collapsed : Visibility.Visible;
        BackgroundQualityToggle.IsEnabled = Engine.HasBackgroundQuality;
        bool loading = _loading;
        _loading = true; // setting IsOn here is not the person's click
        BackgroundQualityToggle.IsOn = Engine.HasBackgroundQuality && _settings.BackgroundQuality;
        _loading = loading;
        BackgroundImageRow.Visibility = BackgroundTile == "2" ? Visibility.Visible : Visibility.Collapsed;
        BackgroundImageName.Text = HasOwnBackground ? "Đã chọn ảnh" : "Chưa chọn ảnh: tạm làm mờ";
        UpdateBackgroundHint();
    }

    private bool SourceIsCamera => _windowSource is null && _camera >= 0 && _camera < _kinds.Count && _kinds[_camera] != 2;

    // Every status tick while the section is visible: whether it runs, and why not.
    private void UpdateBackgroundHint()
    {
        if (_settings.BackgroundMode == BackgroundOff)
        {
            BackgroundHint.Text = "Chạy trên máy tính, cho mọi camera (không cho màn hình hay cửa sổ).";
            return;
        }
        Engine.cs_get_background(out var state);
        BackgroundHint.Text = !File.Exists(BackgroundModel) ? "Thiếu tệp mô hình (Assets\\Models): hãy cài lại NiwCam."
            : state.Available == 0 ? "Máy này không chạy được (thiếu Windows ML)."
            : !Engine.HasBackgroundQuality && _settings.BackgroundQuality ? "Chất lượng cao cần bản engine mới hơn."
            : state.Available < 0 ? "Đã dừng vì lỗi. Tắt rồi bật lại để thử lại."
            : !SourceIsCamera ? "Chỉ cho camera: màn hình và cửa sổ giữ nguyên."
            : state.Active != 0 ? $"Đang chạy · {state.InferMs:0} ms mỗi lần tìm người"
            : "Bật khi có ứng dụng dùng camera hoặc cửa sổ này đang mở.";
    }

    private void BackgroundTile_Click(object sender, RoutedEventArgs e)
    {
        string[] id = ((string)((FrameworkElement)sender).Tag).Split(':');
        int mode = int.Parse(id[0]);
        if (mode != BackgroundOff) _settings.LastBackgroundMode = mode;
        if (mode == BackgroundImage) _settings.BackgroundPreset = id.Length > 1 ? id[1] : "";
        _settings.BackgroundMode = mode;
        _settings.Save();
        ShowBackgroundMode();
        PushBackground();
        if (id is ["2"] && !HasOwnBackground) BackgroundImage_Click(sender, e);
    }

    private void BackgroundStrength_ValueChanged(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (_loading) return;
        _settings.BackgroundStrength = (int)Math.Round(e.NewValue);
        _settings.Save();
        PushBackground();
    }

    // The image is copied next to the settings, like the pause picture.
    private async void BackgroundImage_Click(object sender, RoutedEventArgs e)
    {
        var picker = new Windows.Storage.Pickers.FileOpenPicker
        {
            SuggestedStartLocation = Windows.Storage.Pickers.PickerLocationId.PicturesLibrary,
            ViewMode = Windows.Storage.Pickers.PickerViewMode.Thumbnail,
        };
        foreach (string ext in new[] { ".jpg", ".jpeg", ".png", ".bmp", ".gif", ".tif", ".tiff", ".heic", ".webp" }) picker.FileTypeFilter.Add(ext);
        WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
        try
        {
            var file = await picker.PickSingleFileAsync();
            if (file is null) return;
            string dir = AppData.Dir;
            Directory.CreateDirectory(dir);
            string copy = Path.Combine(dir, "background-image" + Path.GetExtension(file.Path).ToLowerInvariant());
            foreach (string old in Directory.GetFiles(dir, "background-image.*")) File.Delete(old);
            File.Copy(file.Path, copy, overwrite: true);
            _settings.BackgroundImage = copy;
            _settings.Save();
            ShowBackgroundMode();
            PushBackground();
        }
        catch (Exception ex)
        {
            BackgroundImageName.Text = "Không dùng được ảnh này: " + ex.Message;
        }
    }

    // Ctrl+Alt+B: off, or back to the last effect.
    private void ToggleBackgroundFromHotkey()
    {
        _settings.BackgroundMode = _settings.BackgroundMode == BackgroundOff ? Math.Max(BackgroundBlur, _settings.LastBackgroundMode) : BackgroundOff;
        _settings.Save();
        ShowBackgroundMode();
        PushBackground();
        HotkeyFeedback(_settings.BackgroundMode == BackgroundOff ? "Đã tắt hiệu ứng nền" : $"Đã bật nền: {BackgroundSummary.Text}");
    }
}
