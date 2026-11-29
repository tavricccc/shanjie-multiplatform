using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
namespace Shanjie_UI;

/// <summary>The family every Shanjie.UI window uses: <c>[appearance] font_family</c> when installed, otherwise Noto Sans
/// (found by <c>font.rs</c>), otherwise the system theme font. The native candidate window applies the same key.</summary>
internal static class UiFont
{
    static readonly List<WeakReference<Control>> roots = [];
    static object? themeDefault;
    static string chosen = "";

    /// <summary>Installed families for the picker, as <c>font.rs</c> lists them; empty when the list is unavailable.</summary>
    internal static IReadOnlyList<string> Families => families.Value;
    static readonly Lazy<IReadOnlyList<string>> families = new(() =>
    {
        try { return Interop.Native.Take(Interop.Native.sj_font_families()).Split('\n', StringSplitOptions.RemoveEmptyEntries); }
        catch (Exception) { return []; }
    });

    /// <summary>The saved name as listed (installed families match case-insensitively), or "" for the automatic choice.</summary>
    internal static string Normalize(string? name)
    {
        string value = name?.Trim() ?? "";
        return value.Length == 0 ? "" : Families.FirstOrDefault(f => string.Equals(f, value, StringComparison.OrdinalIgnoreCase)) ?? "";
    }

    internal static FontFamily? Current => chosen.Length > 0 ? new FontFamily(chosen) : Glass.GlassWindow.Font;

    static bool initialized;
    /// <summary>Reads the saved choice when the first window opens: verification modes isolate the profile first.
    /// A missing or unreadable profile keeps the default.</summary>
    static void Initialize()
    {
        if (initialized) return;
        initialized = true;
        string saved = "";
        try { saved = Models.ProfileStore.Load().Read("appearance", "font_family", ""); } catch (Exception) { }
        Apply(saved);
    }

    /// <summary>A window's root follows the choice from now on; pop-ups follow the theme resource.</summary>
    internal static void Track(Control root)
    {
        Initialize();
        if (Current is { } font) root.FontFamily = font;
        lock (roots) { roots.RemoveAll(r => !r.TryGetTarget(out _)); roots.Add(new(root)); }
    }

    /// <summary>Switches every open window and later pop-up to the family (empty or uninstalled: the default).</summary>
    internal static void Apply(string? name)
    {
        initialized = true;
        chosen = Normalize(name);
        if (Application.Current?.Resources is not { } resources) return;
        themeDefault ??= resources.TryGetValue("ContentControlThemeFontFamily", out var value) ? value : new FontFamily("Segoe UI");
        var font = Current;
        // Pop-ups (drop-downs, tool tips) do not inherit the window's font; they read the theme font.
        resources["ContentControlThemeFontFamily"] = font ?? themeDefault;
        Control[] open;
        lock (roots) open = roots.Select(r => r.TryGetTarget(out var c) ? c : null).OfType<Control>().ToArray();
        foreach (var root in open)
        {
            if (font is not null) root.FontFamily = font;
            else root.ClearValue(Control.FontFamilyProperty);
        }
    }
}
