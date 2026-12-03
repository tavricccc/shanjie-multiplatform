using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Shanjie_UI.ViewModels;
using Windows.Graphics;
namespace Shanjie_UI;
public sealed partial class MainWindow : UserControl
{
    public SettingsViewModel Vm { get; } = new();
    public MainWindow()
    {
        InitializeComponent(); Bindings.Initialize();
        ContentScroll.ViewChanged += (_, _) => ContributorsList.ClosePreviews();
        Host = new Glass.GlassWindow(this, "輕羽注音設定", 840, 680, resizable: true);
        appearance = new(this, Host, Vm); Host.Closed += (_, _) => appearance.Dispose();
        Host.SetCaption(AppTitleBar, Head);
        navHighlight = new Controls.SlidingHighlight(NavLayer, 12); ShowSection(0); ApplyTheme();
        ((FrameworkElement)Nav.Children[0]).SizeChanged += (_, _) => { if (!navPlaced) { navPlaced = true; navHighlight.MoveTo((FrameworkElement)Nav.Children[section], false); } };
        Vm.PropertyChanged += (_, e) => {
            if (e.PropertyName == nameof(Vm.Theme)) ApplyTheme();
            if (e.PropertyName == nameof(Vm.GlassTint)) Host.Tint = (float)(Vm.GlassTint / 100);
            if (e.PropertyName == nameof(Vm.FontChoice)) UiFont.Apply(Vm.FontFamilyName);
            if (e.PropertyName is nameof(Vm.AccentMode) or nameof(Vm.AccentColor) or nameof(Vm.PureBlack) or nameof(Vm.AnimationMode)) appearance.Apply();
            if (e.PropertyName == nameof(Vm.HasChanges) && Vm.HasChanges && StatusBar.Severity == InfoBarSeverity.Success) StatusBar.IsOpen = false;
            // An open bar with no message is an empty strip that eats the bottom of the page.
            if (e.PropertyName == nameof(Vm.Status) && string.IsNullOrWhiteSpace(Vm.Status)) StatusBar.IsOpen = false;
        };
        Differences.Text = "Windows 操作預設採微軟注音的常用鍵位，Tab 與 → 展開表格，關閉即時預測、選字後聯想及上游的額外標點／聲調操作；Esc、候選讀音項與符號鍵盤等仍有差異，見專案文件。載入預設後可逐項調整，再按儲存套用。\n候選順序仍由輕羽注音的詞庫、模型與學習決定。微軟的手寫／部首辨識、雲端功能、舊版引擎與私有詞庫格式不包含在輕羽注音中。";
        RefreshPresets(); ShowLoadFeedback();
        Root.Loaded+=InitializeModels;
        Closed+=(_,_)=>{modelsClosed=true;modelScan?.Cancel();modelOperation?.Cancel();modelWatcher?.Dispose();};
    }
    internal Glass.GlassWindow Host { get; }
    internal Microsoft.UI.Windowing.AppWindow AppWindow => Host.AppWindow;
    internal nint Handle => Host.Handle;
    internal event EventHandler? Closed { add => Host.Closed += value; remove => Host.Closed -= value; }
    internal void Activate() => Host.Activate();
    internal void Close() => Host.Close();
    private void MinimizeWindow(object sender, RoutedEventArgs args) => Host.Minimize(true);
    private async void RefreshLearningStatus(object sender, RoutedEventArgs args)
    {
        var button = (Button)sender; button.IsEnabled = false;
        await RefreshLearningHealth();
        button.IsEnabled = true;
    }
    internal string LearningHealthForVerification => LearningHealthText.Text;
    internal async Task<int> RefreshLearningHealth()
    {
        int status = await Task.Run(() => Interop.Native.sj_learning_status(System.IO.Path.GetFullPath(System.IO.Path.Combine(AppContext.BaseDirectory, "..", "data"))));
        LearningHealthText.Text = status switch {
            1 => "選字學習暫時無法儲存；輸入仍可使用。確認資料夾可寫後，下一次儲存成功會解除提示。",
            0 => "目前常駐核心沒有回報學習儲存失敗。",
            _ => "目前無法讀取儲存狀態；輸入時也可查看候選窗的提示。"
        };
        return status;
    }
    private void CloseWindow(object sender, RoutedEventArgs args) { if (Host.CanClose()) Host.Close(); }
    readonly AppearanceController appearance;
    private void ApplyTheme() { RequestedTheme = Root.RequestedTheme = (ElementTheme)Vm.Theme; appearance.Apply(); }
    private void AccentPicked(object sender, ColorChangedEventArgs args) => Vm.AccentColor = $"#{args.NewColor.R:X2}{args.NewColor.G:X2}{args.NewColor.B:X2}";
    private void OpenAccentPicker(object sender, RoutedEventArgs args)
    {
        if (SettingsViewModel.TryAccent(Vm.AccentColor,out uint rgb)) AccentPicker.Color = AppearanceController.ColorOf(rgb);
    }
    internal FrameworkElement CaptureElement => Root;
    internal void SetPredictionForVerification(bool value) => PredictionToggle.SetToggleForVerification(value);
    internal void SetModelForVerification(int value) => ModelSelector.SelectedIndex = value;
    internal string? ShownModelForVerification => (ModelSelector.SelectedItem as Models.ModelChoice)?.Id;
    internal void SetCapsLockForVerification(bool value) => CapsLockToggle.SetToggleForVerification(value);
    internal void SetMixedModeForVerification(int mode) => MixedModeSelector.SelectedIndex = mode;
    internal int MixedModeCountForVerification => MixedModeSelector.Items.Count;
    internal void SetSpaceCommitsForVerification(bool value) => SpaceCommitsToggle.SetToggleForVerification(value);
    internal void SetSpaceInputsZhuyinForVerification(bool value) => SpaceInputsZhuyinToggle.SetToggleForVerification(value);
    internal void SetSpaceOperatesForVerification(bool value) => SpaceOperatesToggle.SetToggleForVerification(value);
    internal void ShowSpaceOptions() { ShowSection(Pages.Composition); Root.UpdateLayout(); SpaceInputsZhuyinToggle.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0 }); }
    internal static class Pages { public const int General = 0, English = 1, Keys = 2, Punctuation = 3, Composition = 4, Candidates = 5, Appearance = 6, Dictionary = 7, About = 8, Count = 9; }
    private readonly Controls.SlidingHighlight navHighlight;
    private bool navPlaced;
    private int section;
    internal void ShowSection(int index)
    {
        ContributorsList.ClosePreviews(); ModelSelector.CloseOptions();
        section = index;
        var panels = new StackPanel[] { General, English, Keys, Punctuation, Composition, Candidates, Appearance, Dictionary, About };
        for (int i = 0; i < panels.Length; i++) panels[i].Visibility = i == index ? Visibility.Visible : Visibility.Collapsed;
        if (index == Pages.About) StartUpdateCheck();
        for (int i = 0; i < Nav.Children.Count; i++)
        {
            var row = (StackPanel)((Grid)Nav.Children[i]).Children[0];
            var brush = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources[i == index ? "SjText1Brush" : "SjText2Brush"];
            ((Controls.Icon)row.Children[0]).Foreground = brush;
            var text = (TextBlock)row.Children[1]; text.Foreground = brush; text.FontWeight = i == index ? Microsoft.UI.Text.FontWeights.SemiBold : Microsoft.UI.Text.FontWeights.Normal;
        }
        SectionTitle.Text = AutomationName(Nav.Children[index]);
        if (navPlaced) navHighlight.MoveTo((FrameworkElement)Nav.Children[index]);
        ContentScroll.ChangeView(null, 0, null, true);
    }
    private static string AutomationName(UIElement element) => Microsoft.UI.Xaml.Automation.AutomationProperties.GetName(element);
    private void NavTapped(object sender, Microsoft.UI.Xaml.Input.TappedRoutedEventArgs args) => ShowSection(Nav.Children.IndexOf((UIElement)sender));
    internal void ShowModelOptions() { ShowSection(0); Root.UpdateLayout(); ModelSelector.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0 }); }
    internal void ShowAdvancedKeys() { ShowSection(Pages.Punctuation); Root.UpdateLayout(); AdvancedKeys.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0 }); }
    internal void ShowCandidateKeys() { ShowSection(Pages.Candidates); Root.UpdateLayout(); CandidateKeyOptions.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0 }); }
    internal void ShowAppearance() { ShowSection(Pages.Appearance); Root.UpdateLayout(); AppearanceOptions.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0 }); }
    internal void ShowDictionary() { ShowSection(Pages.Dictionary); Root.UpdateLayout(); PersonalDictionaryEditor.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0 }); }
    internal void SetDictionaryForVerification(string text) => PersonalDictionaryEditor.Text = text;
    internal string DictionaryForVerification => PersonalDictionaryEditor.Text;
    internal (bool standard, bool eten) InstalledOptionsForVerification => (StandardKeyboardOption.IsEnabled, EtenKeyboardOption.IsEnabled);
    internal InfoBarSeverity FeedbackForVerification => StatusBar.Severity;
    internal void ShowFeedbackForVerification(InfoBarSeverity severity, string text) { Vm.Status = text; StatusBar.Severity = severity; StatusBar.IsOpen = true; }
    internal void SetInstalledForVerification(uint mask) { Vm.ApplyInstalledKeyboards(mask); ShowLoadFeedback(); }
    private void ShowLoadFeedback() { StatusBar.Severity = InfoBarSeverity.Informational; StatusBar.IsOpen = !string.IsNullOrWhiteSpace(Vm.Status); }
    private void ShiftAllOn(object sender, RoutedEventArgs args) => Vm.SetAllPunctuation(true, true);
    private void ShiftAllOff(object sender, RoutedEventArgs args) => Vm.SetAllPunctuation(true, false);
    private void PlainAllOn(object sender, RoutedEventArgs args) => Vm.SetAllPunctuation(false, true);
    private void PlainAllOff(object sender, RoutedEventArgs args) => Vm.SetAllPunctuation(false, false);
    private void ResetHalfPunctuation(object sender, RoutedEventArgs args) => Vm.ResetHalfPunctuation();
    private List<(string Name, string File)> savedPresets = [];
    private bool refreshingPresets;
    internal void RefreshPresets()
    {
        refreshingPresets = true;
        try {
            savedPresets = SettingsViewModel.SavedPresets();
            Preset.Items.Clear();
            foreach (var name in new[] { "選擇操作預設…", "Windows／微軟注音按鍵（預測關閉）", "上游原版操作" }.Concat(savedPresets.Select(p => p.Name))) Preset.Items.Add(name);
            Preset.SelectedIndex = 0;
        }
        finally { refreshingPresets = false; }
    }
    private void LoadPreset(object sender, SelectionChangedEventArgs args)
    {
        int index = Preset.SelectedIndex;
        if (refreshingPresets || index <= 0) return;
        if (index <= 2) LoadProfile(index == 1);
        else ShowResult(() => Vm.ApplySavedPreset(savedPresets[index - 3].File, savedPresets[index - 3].Name), InfoBarSeverity.Informational);
        refreshingPresets = true; Preset.SelectedIndex = 0; refreshingPresets = false;
    }
    private void ShowResult(Action action, InfoBarSeverity success)
    {
        try { action(); StatusBar.Severity = success; }
        catch (Exception error) when (error is InvalidDataException or IOException or UnauthorizedAccessException) { Vm.Status = error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        StatusBar.IsOpen = true;
    }
    private async void ImportPreset(object sender, RoutedEventArgs args)
    {
        var picker = new Windows.Storage.Pickers.FileOpenPicker(); picker.FileTypeFilter.Add(".ini");
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Handle);
        var file = await picker.PickSingleFileAsync(); if (file is null) return;
        string text;
        try { text = await File.ReadAllTextAsync(file.Path); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { Vm.Status = "無法讀取操作預設：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; StatusBar.IsOpen = true; return; }
        ShowResult(() => Vm.ImportPreset(text, Path.GetFileNameWithoutExtension(file.Path)), InfoBarSeverity.Informational);
        RefreshPresets();
    }
    private async void ExportPreset(object sender, RoutedEventArgs args)
    {
        var picker = new Windows.Storage.Pickers.FileSavePicker { SuggestedFileName = "我的輕羽注音操作" };
        picker.FileTypeChoices.Add("輕羽注音操作預設", [".ini"]);
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Handle);
        var file = await picker.PickSaveFileAsync(); if (file is null) return;
        string? text = null;
        ShowResult(() => { text = Vm.ExportPreset(Path.GetFileNameWithoutExtension(file.Path)); Vm.Status = $"已匯出到 {file.Path}。檔案只包含按鍵與選字操作。"; }, InfoBarSeverity.Success);
        if (text is null) return;
        try { await File.WriteAllTextAsync(file.Path, text); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { Vm.Status = "無法寫入檔案：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; StatusBar.IsOpen = true; }
    }
    internal void LoadProfile(bool windows)
    {
        Vm.Preset(windows); StatusBar.Severity = InfoBarSeverity.Informational; StatusBar.IsOpen = true;
    }
    internal QuickSetupView? QuickSetup { get; private set; }
    /// Covers the settings pages in this window, so the single-instance forwarding and the glass stay as they are.
    internal void OpenQuickSetup(bool reopened = false)
    {
        if (QuickSetup is not null) return;
        Setup.QuickSetupGate.MarkShown();
        QuickSetup = new QuickSetupView(reopened, FinishQuickSetup, () => Host.Minimize(true), () => { if (Host.CanClose()) Host.Close(); });
        NavPane.Visibility = MainPane.Visibility = Visibility.Collapsed;
        QuickSetupLayer.Children.Add(QuickSetup); QuickSetupLayer.Visibility = Visibility.Visible;
        Host.SetCaption(QuickSetup.Caption);
    }
    private void FinishQuickSetup(bool applied)
    {
        QuickSetupLayer.Children.Clear(); QuickSetupLayer.Visibility = Visibility.Collapsed; QuickSetup = null;
        NavPane.Visibility = MainPane.Visibility = Visibility.Visible;
        Host.SetCaption(AppTitleBar, Head);
        // The settings come up under the departing flow: navigation first, then the page.
        var settle = new Controls.Choreography(Microsoft.UI.Xaml.Hosting.ElementCompositionPreview.GetElementVisual(Root).Compositor, 520);
        settle.Enter(NavPane, new System.Numerics.Vector3(-12, 0, 0), 0, 420).Enter(MainPane, new System.Numerics.Vector3(0, 12, 0), 70, 440).Then(() => { });
        if (!applied) return;
        Vm.Load(); RefreshPresets(); Vm.Status = "快速設定已套用。"; StatusBar.Severity = InfoBarSeverity.Success; StatusBar.IsOpen = true;
    }
    private async void ReopenQuickSetup(object sender, RoutedEventArgs args)
    {
        if (Vm.HasChanges)
        {
            var dialog = new ContentDialog { XamlRoot = Root.XamlRoot, RequestedTheme = Root.ActualTheme, Title = "先儲存目前的修改？", Content = "快速設定會從已儲存的設定開始，要先把這裡還沒儲存的修改存起來。", PrimaryButtonText = "儲存並繼續", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Primary };
            if (await dialog.ShowAsync() != ContentDialogResult.Primary || !SaveDraft()) return;
        }
        OpenQuickSetup(true);
    }
    private void Reload(object sender, RoutedEventArgs args) { Vm.Load(); RefreshPresets(); ShowLoadFeedback(); }
    private void Cancel(object sender, RoutedEventArgs args) => Close();
    private void Uninstall(object sender, RoutedEventArgs args)
    {
        // The uninstall window copies itself out of this version folder; settings must not stay open in it.
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(Environment.ProcessPath!, "--uninstall") { UseShellExecute = false }); Close(); }
        catch (Exception error) { StatusBar.Severity = InfoBarSeverity.Error; Vm.Status = "解除安裝未能開始：" + error.Message; StatusBar.IsOpen = true; }
    }
    private async void ClearLearning(object sender, RoutedEventArgs args)
    {
        var dialog = new ContentDialog { XamlRoot = Root.XamlRoot, RequestedTheme = Root.ActualTheme, Title = "清除選字學習？", Content = "會清除本帳號已儲存的選字偏好，個人詞庫與設定會保留。", PrimaryButtonText = "清除", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close };
        if (await dialog.ShowAsync() != ContentDialogResult.Primary) return;
        await ClearLearningConfirmed();
    }
    internal async Task ClearLearningConfirmed()
    {
        try { await Task.Run(Models.ProfileStore.ClearLearning); Vm.Status = "已清除選字學習。"; StatusBar.Severity = InfoBarSeverity.Success; }
        catch (Exception error) when (error is InvalidDataException or IOException or UnauthorizedAccessException or TimeoutException) { Vm.Status = "無法清除學習：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        StatusBar.IsOpen = true;
    }
    private void Save(object sender, RoutedEventArgs args)
        => SaveDraft();
    private void Restart(object sender, RoutedEventArgs args) => RestartInput();
    internal void RestartInput()
    {
        if (Vm.HasChanges && !SaveDraft()) return;
        try { Vm.Load(); Models.ProfileStore.Restart(); Vm.Status = "已通知輕羽注音重新啟動並讀取已儲存設定。正在輸入的組字會先提交。"; StatusBar.Severity = InfoBarSeverity.Success; }
        catch (InvalidDataException error) { Vm.Status = "無法重新啟動輸入法：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        catch (IOException error) { Vm.Status = "無法讀取已儲存設定：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        catch (UnauthorizedAccessException error) { Vm.Status = "無法讀取個人設定：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        StatusBar.IsOpen = true;
    }
    internal bool SaveDraft()
    {
        bool saved = false;
        try { Vm.Save(); StatusBar.Severity = InfoBarSeverity.Success; saved = true; }
        catch (InvalidDataException error) { Vm.Status = error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        catch (IOException error) { Vm.Status = "無法儲存設定：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        catch (UnauthorizedAccessException error) { Vm.Status = "無法寫入個人設定：" + error.Message; StatusBar.Severity = InfoBarSeverity.Error; }
        StatusBar.IsOpen = true;
        return saved;
    }
}
