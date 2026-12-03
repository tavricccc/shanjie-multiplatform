using Microsoft.UI.Xaml;
using Shanjie_UI.Setup;
using Windows.Graphics;
namespace Shanjie_UI.Verification;

/// <summary>Offscreen check of the setup pages. Never starts featherkey-manager or touches the install.</summary>
internal static class SetupVerifier
{
    private static void Check(bool condition, string message) { if (!condition) throw new InvalidDataException(message); }

    /// <summary>Update channel filtering against a canned release list served on 127.0.0.1; nothing leaves the machine.</summary>
    private static async Task CheckUpdateChannels()
    {
        int port;
        using (var probe = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0)) { probe.Start(); port = ((System.Net.IPEndPoint)probe.LocalEndpoint).Port; }
        using var listener = new System.Net.HttpListener();
        listener.Prefixes.Add($"http://127.0.0.1:{port}/");
        listener.Start();
        string body = "[]";
        var server = Task.Run(async () =>
        {
            while (listener.IsListening)
            {
                try
                {
                    var context = await listener.GetContextAsync();
                    byte[] bytes = System.Text.Encoding.UTF8.GetBytes(body);
                    context.Response.ContentType = "application/json";
                    await context.Response.OutputStream.WriteAsync(bytes);
                    context.Response.Close();
                }
                catch (Exception) { break; }
            }
        });
        string Release(string tag, bool pre) => $$"""
            {"draft":false,"tag_name":"v{{tag}}","prerelease":{{(pre ? "true" : "false")}},"body":"","published_at":"2026-01-01T00:00:00Z","html_url":"http://127.0.0.1:{{port}}/r/{{tag}}",
             "assets":[{"name":"Featherkey-Windows-Setup.exe","size":1,"browser_download_url":"http://127.0.0.1:{{port}}/a/{{tag}}/exe"},
                       {"name":"Featherkey-Windows-Setup.exe.sha256","size":1,"browser_download_url":"http://127.0.0.1:{{port}}/a/{{tag}}/sha"}]}
            """;
        string[] data = [Path.Combine(Path.GetTempPath(), "shanjie-channel-" + Guid.NewGuid().ToString("N")), Path.Combine(Path.GetTempPath(), "shanjie-channel-" + Guid.NewGuid().ToString("N"))];
        var uri = new Uri($"http://127.0.0.1:{port}/");
        try
        {
            // Stable channel (default for a stable build) hides a newer beta; switching shows it and is remembered.
            body = $"[{Release("0.15.3", false)},{Release("0.15.4-beta.1", true)}]";
            // Installers for the running or an older version, under either name, go; a newer download and other files stay.
            string updates = Path.Combine(data[0], "updates");
            Directory.CreateDirectory(updates);
            string[] installed = ["Featherkey-Windows-Setup-0.15.3.exe", "Featherkey-Windows-Setup-0.15.3-beta.2.exe", "Shanjie-Windows-Setup-0.16.0.exe"];
            string[] untouched = ["Featherkey-Windows-Setup-0.15.4-beta.1.exe", "Other-Windows-Setup-0.1.0.exe", "notes.txt"];
            foreach (string name in installed.Concat(untouched)) File.WriteAllText(Path.Combine(updates, name), "");
            using (var service = new UpdateService("0.15.3", data[0], uri))
            {
                Check(installed.All(name => !File.Exists(Path.Combine(updates, name))), "Installers for the installed version were kept");
                Check(untouched.All(name => File.Exists(Path.Combine(updates, name))), "A newer download or an unrelated file was removed");
                await service.CheckAsync(CancellationToken.None);
                Check(service.Channel == UpdateChannel.Stable && service.State == UpdateState.UpToDate && service.Choices.Count == 0, "Stable channel offered a beta");
                Check(service.SetChannel(UpdateChannel.Prerelease), "Channel could not be switched");
                await service.CheckAsync(CancellationToken.None);
                Check(service.Latest?.Version == "0.15.4-beta.1" && service.Latest.Prerelease, "Beta channel did not offer the beta");
                // Leaving the channel drops its release, so a failed re-check cannot download it.
                Check(service.SetChannel(UpdateChannel.Stable), "Channel could not be switched back");
                Check(service.Latest is null && service.Choices.Count == 0 && service.State == UpdateState.Idle, "Switching channel kept the old channel's release");
                Check(service.SetChannel(UpdateChannel.Prerelease), "Channel could not be switched again");
            }
            using (var again = new UpdateService("0.15.3", data[0], uri)) Check(again.Channel == UpdateChannel.Prerelease, "Update channel was not remembered");

            // A beta build defaults to the beta channel, sees the next beta, and prefers its own stable release over later betas.
            body = $"[{Release("0.15.3", false)},{Release("0.15.4-beta.1", true)},{Release("0.15.4-beta.2", true)}]";
            using (var beta = new UpdateService("0.15.4-beta.1", data[1], uri))
            {
                Check(beta.Channel == UpdateChannel.Prerelease, "A beta build did not default to the beta channel");
                await beta.CheckAsync(CancellationToken.None);
                Check(beta.Latest?.Version == "0.15.4-beta.2", "Beta build was not offered the next beta");
                body = $"[{Release("0.15.3", false)},{Release("0.15.4-beta.2", true)},{Release("0.15.4", false)}]";
                await beta.CheckAsync(CancellationToken.None);
                Check(beta.Choices.Count == 1 && beta.Latest?.Version == "0.15.4" && !beta.Latest.Prerelease, "Stable release did not replace the older beta");
            }
            // Without a manual choice the channel follows the installed build, so upgrading to the stable release leaves the beta channel.
            using (var upgraded = new UpdateService("0.15.4", data[1], uri)) Check(upgraded.Channel == UpdateChannel.Stable, "A stable build without a manual choice stayed on the beta channel");
            // A manual choice is kept across upgrades.
            using (var chosen = new UpdateService("0.15.4-beta.2", data[0], uri)) Check(chosen.Channel == UpdateChannel.Prerelease, "A manual channel choice was lost on upgrade");
            File.WriteAllText(Path.Combine(data[0], "update-channel.txt"), "stable");
            using (var kept = new UpdateService("0.15.4-beta.2", data[0], uri)) Check(kept.Channel == UpdateChannel.Stable, "A beta build overrode the manual stable choice");
        }
        finally
        {
            listener.Stop();
            await server;
            foreach (var folder in data) try { Directory.Delete(folder, true); } catch (IOException) { }
        }
    }

    /// <summary>Scheduled checks show the same version at most once a day; a newer version does not wait.</summary>
    private static void CheckUpdateNotice()
    {
        string folder = Path.Combine(Path.GetTempPath(), "shanjie-notice-" + Guid.NewGuid().ToString("N"));
        var now = new DateTimeOffset(2026, 1, 1, 0, 0, 0, TimeSpan.Zero);
        try
        {
            var notice = new UpdateNotice(folder);
            Check(notice.Enabled, "Automatic checks must default to on");
            Check(notice.ShouldShow("1.0.0", now), "A first notice was withheld");
            notice.Shown("1.0.0", now);
            Check(!notice.ShouldShow("1.0.0", now.AddHours(23)), "Shown twice within the day");
            Check(new UpdateNotice(folder).ShouldShow("1.0.0", now.AddHours(24)), "Not shown again the next day");
            Check(notice.ShouldShow("1.0.1", now.AddHours(1)), "A newer version waited for the older notice");
            File.WriteAllText(Path.Combine(folder, "update-notice.txt"), "garbage");
            Check(notice.ShouldShow("1.0.0", now), "An unreadable record withheld the notice");
            notice.Enabled = false;
            Check(!new UpdateNotice(folder).Enabled, "Turning automatic checks off was not remembered");
            notice.Enabled = true;
            Check(new UpdateNotice(folder).Enabled, "Turning automatic checks on was not remembered");
        }
        finally { try { Directory.Delete(folder, true); } catch (IOException) { } }
    }

    private static async Task CaptureUpdateCard(string output)
    {
        var release = new UpdateRelease("0.16.0-beta.12", "", new DateTimeOffset(2026, 11, 5, 0, 0, 0, TimeSpan.Zero), 90_000_000, "http://127.0.0.1/", true);
        foreach (var theme in new[] { ElementTheme.Light, ElementTheme.Dark })
        {
            var card = new UpdateCard(release);
            card.SetThemeForVerification(theme);
            card.Host.AppWindow.Move(new PointInt32(-12000, -12000));
            card.Host.AppWindow.Show(false);
            await Task.Delay(400);
            await VisualVerifier.Capture(card.CaptureElement, Path.Combine(output, $"update-card-{theme.ToString().ToLowerInvariant()}.png"));
        }
    }

    public static async Task Run(string output)
    {
        string invalidNotes=Path.Combine(Path.GetTempPath(),"shanjie-notes-"+Guid.NewGuid().ToString("N")+".json");
        try
        {
            File.WriteAllText(invalidNotes,"{ not a catalog");
            Check(Models.ModelCatalog.CachedNotes(invalidNotes).Count==0,"An invalid notes cache must read as no notes");
        }
        finally { File.Delete(invalidNotes); }

        var upgrade = SetupStatus.Parse("""{"installed_version":"0.11.0","keyboards":2,"listed":2,"package_version":"0.12.0","registered32":2,"registered64":2,"target":"C:\\Program Files\\Featherkey"}""");
        Check(upgrade.Installed && upgrade.SuggestedKeyboard == 2 && upgrade.Target == @"C:\Program Files\Featherkey", "Install status parsing failed");
        var fresh = SetupStatus.Parse("""{"installed_version":null,"keyboards":null,"listed":0,"package_version":"0.12.0","registered32":0,"registered64":0,"target":"C:\\Program Files\\Featherkey"}""");
        Check(!fresh.Installed && fresh.SuggestedKeyboard == 1, "Fresh install status parsing failed");
        Check(SetupStatus.Parse("""{"package_version":"0.12.0","listed":1,"registered64":1,"registered32":0}""").KeyboardSummary.Contains("不一致"), "Inconsistent registration was not reported");
        Check(SetupEvent.Parse("""{"stage":"Copy","status":"running","done":25,"total":600}""") is { Done: 25, Total: 600 }, "Progress line parsing failed");
        Check(SetupEvent.Parse("not json") is null && SetupEvent.Parse("""{"status":"started"}""") is null, "Malformed progress lines were accepted");

        // Update ordering: a beta is newer than the stable release before it and older than its own stable release.
        string[] ascending = ["0.15.3", "0.15.4-beta.1", "0.15.4-beta.2", "0.15.4-beta.10", "0.15.4", "0.15.10", "0.16.0"];
        for (int i = 0; i < ascending.Length; i++)
            for (int j = 0; j < ascending.Length; j++)
                Check(Math.Sign(UpdateService.Compare(ascending[i], ascending[j])) == Math.Sign(i.CompareTo(j)), $"Version order wrong: {ascending[i]} vs {ascending[j]}");
        var running = UpdateService.RunningVersion();
        Check(System.Text.RegularExpressions.Regex.IsMatch(running, @"^\d+\.\d+\.\d+(-beta\.\d+)?$"), $"Running version has an unexpected format: {running}");
        await CheckUpdateChannels();
        CheckUpdateNotice();
        await CaptureUpdateCard(output);

        // The update button must keep the themed style in every state; a null style falls back to the native button.
        var themed = Application.Current.Resources;
        foreach (var state in Enum.GetValues<UpdateState>())
        {
            var expected = (Style)themed[state is UpdateState.Available or UpdateState.Ready ? "SjAccentButton" : "SjTextButton"];
            Check(ReferenceEquals(MainWindow.ButtonStyle(state), expected), $"Update button is not themed in state {state}");
        }

        foreach (var theme in new[] { ElementTheme.Light, ElementTheme.Dark })
        {
            string suffix = theme == ElementTheme.Light ? "light" : "dark";
            var install = Open(false, theme);
            await Task.Delay(400);
            Check(!install.PrimaryEnabledForVerification, "Next was enabled before the install status loaded");
            install.ShowStatusErrorForVerification("找不到安裝程式的資料檔。");
            await Task.Delay(300);
            await VisualVerifier.Capture(install.CaptureElement, Path.Combine(output, $"setup-status-error-{suffix}.png"));
            install.ShowStatus(upgrade);
            Check(install.PrimaryEnabledForVerification && install.PrimaryForVerification == "下一步", "Welcome page actions failed");
            await VisualVerifier.Capture(install.CaptureElement, Path.Combine(output, $"setup-welcome-{suffix}.png"));
            install.Show(SetupWindow.Page.Keyboard);
            Check(install.KeyboardForVerification == 2 && install.PrimaryForVerification == "安裝", "Keyboard page did not keep the installed choice");
            await VisualVerifier.Capture(install.CaptureElement, Path.Combine(output, $"setup-keyboard-{suffix}.png"));

            install.Show(SetupWindow.Page.Progress);
            foreach (var line in new[] {
                """{"stage":"Verify","status":"started","message":""}""", """{"stage":"Verify","status":"succeeded","message":""}""",
                """{"stage":"Copy","status":"started","message":""}""", """{"stage":"Copy","status":"running","done":300,"total":600}""" })
                install.Apply(SetupEvent.Parse(line)!);
            Check(install.PrimaryForVerification == "", "Actions were available during the install");
            var steps = install.StepsForVerification;
            Check(steps[0].State == StepState.Succeeded && steps[1].State == StepState.Running && steps[2].State == StepState.Pending, "Step states did not follow progress");
            await VisualVerifier.Capture(install.CaptureElement, Path.Combine(output, $"setup-progress-{suffix}.png"));
            install.Apply(SetupEvent.Parse("""{"stage":"Copy","status":"succeeded","message":""}""")!);
            install.Apply(SetupEvent.Parse("""{"stage":"Validate","status":"failed","message":"x64 安裝註冊校驗失敗。"}""")!);
            install.Apply(SetupEvent.Parse("""{"stage":"Rollback","status":"started","message":""}""")!);
            install.Finish(new(SetupOutcome.Failed, "安裝未完成，已回復安裝前狀態：x64 安裝註冊校驗失敗。\n紀錄：C:\\Program Files\\Featherkey\\.installer-recovery\\1"));
            Check(steps.Any(s => s.Stage == "Rollback" && s.State == StepState.Failed) && install.PrimaryForVerification == "關閉", "Failed install page failed");
            await VisualVerifier.Capture(install.CaptureElement, Path.Combine(output, $"setup-failed-{suffix}.png"));

            var done = Open(false, theme);
            done.ShowStatus(fresh);
            done.Finish(new(SetupOutcome.Succeeded, "已更新輕羽注音，並設定登入後啟動常駐核心。"));
            Check(done.PrimaryForVerification == "開啟設定" && done.StepsForVerification.All(s => s.State == StepState.Pending), "Completed install page failed");
            await VisualVerifier.Capture(done.CaptureElement, Path.Combine(output, $"setup-done-{suffix}.png"));

            var uninstall = Open(true, theme);
            uninstall.ShowStatus(upgrade);
            Check(uninstall.PrimaryForVerification == "解除安裝", "Uninstall page actions failed");
            await VisualVerifier.Capture(uninstall.CaptureElement, Path.Combine(output, $"uninstall-{suffix}.png"));
            uninstall.Finish(new(SetupOutcome.Cancelled, "已取消系統管理員權限要求，沒有修改任何內容。"));
            Check(uninstall.PrimaryForVerification == "關閉", "Cancelled uninstall page failed");
            await VisualVerifier.Capture(uninstall.CaptureElement, Path.Combine(output, $"uninstall-cancelled-{suffix}.png"));
        }
    }

    // Closing the last window ends the app, so every test window stays open until the run ends.
    private static readonly List<SetupWindow> windows = [];
    private static SetupWindow Open(bool uninstall, ElementTheme theme)
    {
        // Keep verification away from the user's windows and never activate the test surfaces.
        var window = new SetupWindow(uninstall);
        window.AppWindow.Move(new PointInt32(-12000, -12000)); window.AppWindow.Show(false);
        window.SetThemeForVerification(theme);
        windows.Add(window);
        return window;
    }
}
