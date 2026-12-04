using CommunityToolkit.Mvvm.ComponentModel;
using Shanjie_UI.Models;
using System.Globalization;
using System.Text.Json;
namespace Shanjie_UI.ViewModels;
public partial class SettingsViewModel : ObservableObject
{
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CandidateHelp)), NotifyPropertyChangedFor(nameof(RightActionLabel))] public partial int Interaction { get; set; }
    public string RightActionLabel => Interaction == 0 ? "Tab 與 → 右方向鍵" : "→ 右方向鍵";
    [ObservableProperty] public partial int Trigger { get; set; }
    [ObservableProperty] public partial int Anchor { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CandidateHelp))] public partial int CandidateLayout { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(RankingByApp))] public partial int Ranking { get; set; }
    public bool RankingByApp => Ranking == 0;
    /// `[engine] chat_apps`, one executable name per line.
    [ObservableProperty] public partial string ChatApps { get; set; } = "";
    public int Model => 5;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(ModelHelp)), NotifyPropertyChangedFor(nameof(ModelAdvisories))] public partial int ModelVariant { get; set; }
    [ObservableProperty] public partial bool ShiftToggle { get; set; }
    [ObservableProperty] public partial int ShiftSide { get; set; }
    [ObservableProperty] public partial bool CtrlSpaceToggle { get; set; }
    [ObservableProperty] public partial bool WidthToggle { get; set; }
    [ObservableProperty] public partial bool CtrlPunctuation { get; set; }
    [ObservableProperty] public partial bool InitialChinese { get; set; }
    [ObservableProperty] public partial bool InitialFullWidth { get; set; }
    [ObservableProperty] public partial bool CapsLockEnglish { get; set; }
    [ObservableProperty] public partial int Escape { get; set; }
    [ObservableProperty] public partial bool SpaceAfterCommit { get; set; }
    [ObservableProperty] public partial bool SpaceCommits { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CandidateHelp)), NotifyPropertyChangedFor(nameof(CanWrapSpacePages))] public partial bool SpaceOperates { get; set; }
    [ObservableProperty] public partial bool PinyinSpaceConverts { get; set; }
    [ObservableProperty] public partial bool SpaceInputsZhuyin { get; set; }
    [ObservableProperty] public partial bool ZhuyinOnly { get; set; }
    partial void OnZhuyinOnlyChanged(bool value) => NotifyAbbreviation();
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CanWrapSpacePages))] public partial bool SpacePages { get; set; }
    public bool CanWrapSpacePages => (SpaceOperates && SpacePages) || RightAction == 1;
    [ObservableProperty] public partial bool WrapPages { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CandidateHelp)), NotifyPropertyChangedFor(nameof(CanWrapSpacePages))] public partial int RightAction { get; set; }
    [ObservableProperty] public partial bool BackquoteSymbols { get; set; }
    [ObservableProperty] public partial bool CodeInput { get; set; }
    [ObservableProperty] public partial bool Learning { get; set; }
    [ObservableProperty] public partial bool Associations { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(PredictionShown))] public partial bool Prediction { get; set; }
    public bool CanChoosePrediction => !AbbreviationEnabled;
    public bool PredictionShown { get => Prediction || AbbreviationEnabled; set { if (CanChoosePrediction) Prediction = value; } }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(RerankLevelEnabled))] public partial bool Demote { get; set; }
    [ObservableProperty] public partial bool AcgPack { get; set; }
    public string AcgPackDescription { get; } = DescribeAcgPack(Path.Combine(AppContext.BaseDirectory, "..", "data", "packs", "acg.json"));

    internal static string DescribeAcgPack(string metadataPath)
    {
        const string description = "約四萬五千個作品名與角色名，來自中文維基百科（CC BY-SA 4.0）。關閉後選字結果與沒有詞包時相同；變更會重新載入核心。";
        try
        {
            using var stream = File.OpenRead(metadataPath);
            if (stream.Length > 64 * 1024) return description;
            using var document = JsonDocument.Parse(stream);
            if (document.RootElement.ValueKind == JsonValueKind.Object
                && document.RootElement.TryGetProperty("latest_source_revision", out var revision)
                && revision.ValueKind == JsonValueKind.String
                && DateTimeOffset.TryParseExact(revision.GetString(), "yyyy-MM-dd'T'HH:mm:ss'Z'", CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var date))
            {
                return description + " 資料更新至 " + date.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture) + "（維基百科）。";
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException) { }
        return description;
    }

    [ObservableProperty] public partial bool QuotePack { get; set; }
    [ObservableProperty] public partial bool ItPack { get; set; }
    [ObservableProperty] public partial bool BeautyPack { get; set; }
    [ObservableProperty] public partial bool MemePack { get; set; }
    /// Upstream makes no rerank job while 避免敏感詞 is off, so both rerank choices grey with it.
    [ObservableProperty, NotifyPropertyChangedFor(nameof(RerankLevelEnabled))] public partial bool Rerank { get; set; }
    [ObservableProperty] public partial int RerankLevel { get; set; } = 1;
    public bool RerankLevelEnabled => Demote && Rerank;
    [ObservableProperty] public partial bool FuzzyEnEng { get; set; }
    [ObservableProperty] public partial bool FuzzyZhZ { get; set; }
    [ObservableProperty] public partial bool FuzzyChC { get; set; }
    [ObservableProperty] public partial bool FuzzyShS { get; set; }
    [ObservableProperty] public partial bool FuzzyAdjacent { get; set; }
    [ObservableProperty] public partial bool FuzzyOneSym { get; set; }
    [ObservableProperty] public partial bool Abbreviation { get; set; }
    public bool AbbreviationEnabled => IsZhuyin && !ZhuyinOnly && Abbreviation;
    public bool CanUseEnglishMixing => IsZhuyin && !AbbreviationEnabled;
    partial void OnAbbreviationChanged(bool value) => NotifyAbbreviation();
    private void NotifyAbbreviation()
    {
        OnPropertyChanged(nameof(AbbreviationEnabled));
        OnPropertyChanged(nameof(CanChoosePrediction));
        OnPropertyChanged(nameof(PredictionShown));
        OnPropertyChanged(nameof(CanUseEnglishMixing));
        OnPropertyChanged(nameof(SupportsUpstreamEnglish));
        OnPropertyChanged(nameof(UsesUpstreamEnglish));
        NotifyReadingPanel();
    }
    [ObservableProperty] public partial bool Tone3Sandhi { get; set; }
    /// Adjacent keys only exist for the standard layout (upstream fuzzy-input section 2.2).
    public bool SupportsFuzzyAdjacent => Keyboard is 0 or 1;
    [ObservableProperty] public partial bool EnglishKeyOrder { get; set; }
    [ObservableProperty] public partial bool PunctuationKeepsReading { get; set; }
    [ObservableProperty] public partial int PunctuationLayout { get; set; }
    partial void OnPunctuationLayoutChanged(int value)
    {
        foreach (var key in ShiftKeys.Concat(PlainKeys)) key.SetLayout(value == 1);
    }
    [ObservableProperty] public partial bool CjkSpacing { get; set; }
    [ObservableProperty] public partial bool UseContext { get; set; }
    [ObservableProperty] public partial bool Alphanumeric { get; set; }
    [ObservableProperty] public partial bool MixedTolerance { get; set; }
    [ObservableProperty] public partial bool MixedEnglishWriting { get; set; }
    [ObservableProperty] public partial bool AddWord { get; set; }
    [ObservableProperty] public partial int AddWordSide { get; set; }
    [ObservableProperty] public partial int AddWordShortcut { get; set; }
    [ObservableProperty] public partial double AddWordInterval { get; set; } = 450;
    [ObservableProperty] public partial int MixedMode { get; set; }
    [ObservableProperty] public partial bool EnglishOverwrite { get; set; }
    [ObservableProperty] public partial bool EnglishReversalGuard { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CandidateHelp))] public partial bool EnterToCursor { get; set; }
    public bool SupportsUpstreamEnglish => Keyboard<2 && IsZhuyin && !AbbreviationEnabled;
    public bool UsesUpstreamEnglish => SupportsUpstreamEnglish && MixedMode == 2;
    partial void OnMixedModeChanged(int value) { OnPropertyChanged(nameof(UsesUpstreamEnglish)); NotifyReadingPanel(); }
    /// Display name of the mode stored as `[input] mixed_input`; change it here and every settings text follows.
    public const string RawKeyMixingName = "原鍵混打";
    public string RawKeyMixingLabel => RawKeyMixingName;
    public string MixedModeNote => $"{RawKeyMixingName}：按鍵排不成合法注音就當英文，組字區先顯示英文按鍵並提示注音，輸入聲調後轉成中文，Enter 保留英文；一定會開啟組字面板。事後判斷：注音不可能是想打的字時（重打同一個位置、按空白或聲調後音節不存在）整段變回原本的按鍵當英文，馬上按 Esc 可變回注音；ai、up 這類也是注音的字，按 ↓ 從候選最後兩項選英文。事後判斷下 Shift＋字母可開始英文組字段；事後判斷僅支援標準注音。倚天可使用{RawKeyMixingName}；跟隨配置時依實際鍵盤生效。使用事後判斷時，數字列的鍵也會打出數字（例如 2026年、3.14），由前文判斷是數字還是注音。";
    public string MixedToleranceHelp => $"只修正{RawKeyMixingName}的相鄰重複鍵；事後判斷的英文段保持原樣。預設關閉，原始按鍵可由候選選回。";
    public string MixedEnglishWritingHelp => $"只在{RawKeyMixingName}生效：套用英文正式拼寫表（如 ChatGPT、GitHub、macOS），保留{RawKeyMixingName}判斷、容錯與刻意輸入的大小寫。預設開啟。";
    /// The mode needs the panel for its Zhuyin hint (`Document::reading_panel`). The stored choice survives, so leaving the mode restores it.
    public bool UsesRawKeyMixing => IsZhuyin && !AbbreviationEnabled && MixedMode == 1;
    public bool CanChooseReadingPanel => !UsesRawKeyMixing;
    public bool ReadingPanelShown { get => ReadingPanel || UsesRawKeyMixing; set { if (!UsesRawKeyMixing) ReadingPanel = value; } }
    public string ReadingPanelHelp => (UsesRawKeyMixing ? $"「{RawKeyMixingName}」要靠這個面板顯示注音提示，選用時固定開啟。" : "預設關閉，組字只顯示在 App 內，沒有候選時不顯示面板；可依需要開啟。")
        + "開啟後在候選窗位置顯示整句組字，游標移進句子時會標出游標所在的字（游標在句尾時不標）。";
    private void NotifyReadingPanel()
    {
        OnPropertyChanged(nameof(UsesRawKeyMixing)); OnPropertyChanged(nameof(CanChooseReadingPanel));
        OnPropertyChanged(nameof(ReadingPanelShown)); OnPropertyChanged(nameof(ReadingPanelHelp));
    }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(ReadingPanelShown))] public partial bool ReadingPanel { get; set; }
    partial void OnKeyboardChanged(int value)
    {
        NotifyAbbreviation();
        RefreshHalfPunctKeys();
    }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(IsZhuyin)), NotifyPropertyChangedFor(nameof(CanCustomizeHalfPunct)), NotifyPropertyChangedFor(nameof(SupportsUpstreamEnglish)), NotifyPropertyChangedFor(nameof(UsesUpstreamEnglish)), NotifyPropertyChangedFor(nameof(SupportsFuzzyAdjacent))] public partial int Keyboard { get; set; }
    public bool IsZhuyin => Keyboard < 3;
    [ObservableProperty] public partial bool StandardInstalled { get; set; } = true;
    [ObservableProperty] public partial bool EtenInstalled { get; set; } = true;
    [ObservableProperty] public partial string InstalledKeyboardHelp { get; set; } = "";
    [ObservableProperty] public partial bool SymbolKeyboard { get; set; }
    public Models.PunctuationKey[] ShiftKeys { get; } = Models.PunctuationKey.ShiftRow();
    public Models.PunctuationKey[] PlainKeys { get; } = Models.PunctuationKey.PlainRow();
    internal const int HalfPunctDefaultMask = 0x006099FF;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CanCustomizeHalfPunct))] public partial bool HalfPunct { get; set; }
    public bool CanCustomizeHalfPunct => IsZhuyin && HalfPunct;
    public Models.PunctuationKey[] HalfPunctKeys { get; } = Models.PunctuationKey.HalfWidthRow();
    private void RefreshHalfPunctKeys()
    {
        var eten = Keyboard == 2 || (Keyboard == 0 && !StandardInstalled && EtenInstalled);
        HalfPunctKeys[22].Available = !eten; // unshifted =
        HalfPunctKeys[26].Available = !eten; // unshifted apostrophe
    }
    public bool ShiftPunctuation => ShiftKeys.Any(k => k.IsOn);
    [ObservableProperty] public partial bool StandaloneTones { get; set; }
    [ObservableProperty] public partial bool CtrlBackslash { get; set; }
    [ObservableProperty] public partial bool ForgetCandidate { get; set; }
    [ObservableProperty] public partial bool ModeIndicator { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CandidateHelp))] public partial bool EnterCommits { get; set; }
    [ObservableProperty] public partial bool UpCycles { get; set; }
    [ObservableProperty] public partial bool BackspaceDeletes { get; set; }
    [ObservableProperty] public partial bool EnglishHint { get; set; }
    [ObservableProperty] public partial string DictionaryText { get; set; } = "";
    [ObservableProperty] public partial int Theme { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CustomAccent))] public partial int AccentMode { get; set; }
    public bool CustomAccent => AccentMode == 2;
    [ObservableProperty] public partial string AccentColor { get; set; } = "#5874C9";
    [ObservableProperty] public partial bool PureBlack { get; set; }
    [ObservableProperty] public partial int AnimationMode { get; set; }
    internal static bool TryAccent(string value, out uint rgb)
    {
        string hex = value.StartsWith('#') ? value[1..] : value;
        return uint.TryParse(hex, System.Globalization.NumberStyles.AllowHexSpecifier, System.Globalization.CultureInfo.InvariantCulture, out rgb) && hex.Length == 6;
    }
    internal string AppearanceDocument() => $"[appearance]\naccent={new[] { "default", "windows", "custom" }[Math.Clamp(AccentMode,0,2)]}\naccent_color={(TryAccent(AccentColor,out uint rgb) ? $"#{rgb:X6}" : "#5874C9")}\npure_black={(PureBlack ? 1 : 0)}\nanimation={new[] { "system", "on", "off" }[Math.Clamp(AnimationMode,0,2)]}\n";
    [ObservableProperty] public partial double FontSize { get; set; }
    /// <summary>Picker entries: the automatic choice, then every installed family.</summary>
    public IReadOnlyList<string> FontChoices { get; } = (string[])["預設字體", .. UiFont.Families];
    /// <summary>Index into <see cref="FontChoices"/>; 0 keeps the automatic family (Noto Sans or the system font).</summary>
    [ObservableProperty] public partial int FontChoice { get; set; }
    internal string FontFamilyName => FontChoice > 0 && FontChoice < FontChoices.Count ? FontChoices[FontChoice] : "";
    internal int FontIndex(string? name)
    {
        string listed = UiFont.Normalize(name);
        int index = listed.Length == 0 ? -1 : FontChoices.Skip(1).ToList().IndexOf(listed);
        return index < 0 ? 0 : index + 1;
    }
    /// <summary>Glass density (玻璃濃度): the tint layer's opacity in percent, default 42.</summary>
    [ObservableProperty] public partial double GlassTint { get; set; }
    [ObservableProperty] public partial string Status { get; set; } = "";
    [ObservableProperty, NotifyPropertyChangedFor(nameof(DraftHelp))] public partial bool HasChanges { get; set; }
    public string DraftHelp => HasChanges ? "尚未儲存" : "已載入設定";
    public string CandidateHelp => (RightAction switch {
        1 => Interaction == 0 ? "↑／↓ 或 ← 選字；Tab 或 → 換下一頁。" : "← 或 ↑／↓ 選字；→ 換下一頁。Tab 關閉候選並交給 App。",
        2 => Interaction == 0 ? "↑／↓ 逐項選字；Tab 或 → 展開候選清單。" : "← 選字、→ 展開候選清單；↑／↓ 逐項移動。Tab 關閉候選並交給 App。",
        _ => Interaction == 0 ? "↑／↓ 或 ←／→ 選字，Tab 移到下一候選。" : "←／→ 或 ↑／↓ 選字。Tab 關閉候選並交給 App。"
    })
        + (CandidateLayout == 0 ? "展開後每欄十項，由上往下排列，左右切換直欄。" : "展開後每列五項，由左到右排列，上下移動橫列。")
        + "編號跨頁接續；數字鍵 1～9 選當頁對應項目，0 選當頁第十項。"
        + (SpaceOperates ? "空白依下方設定操作候選。" : "空白不操作候選。")
        + (EnterCommits ? (EnterToCursor ? "Enter 選字並提交游標前的組字。" : "Enter 選字並提交整句。") : "Enter 選字後保留組字。");
    public string ModelHelp => AvailableModels.Any(m=>m.Id==ModelId)
        ? "儲存後先提交目前組字，再套用所選模型；個人詞庫及學習資料保留。內建配套供離線及失效備援使用。"
            +(ModelId!=ModelCatalog.Builtin&&AvailableModels.First(m=>m.Id==ModelId).Catalog is null?"\n"+ModelCatalog.Notes(null):"")
        : "所選配套目前不存在或未通過驗證，輸入時使用內建模型。原選擇已保留，可重新下載；選取其他模型並儲存可更換。";
    public IReadOnlyList<ModelAdvisory> ModelAdvisories => AvailableModels.FirstOrDefault(m=>m.Id==ModelId)?.Catalog?.Advisories??[];
}
