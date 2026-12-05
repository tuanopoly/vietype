// Live test for the update check (roadmap U1, decision D20). Run through:
//   tests\live.ps1 update -Latest <version> [-Parts child,notice,check,off,toast] [-Out folder]
//
// Parts:
//   child   runs vietype.exe --check-update (one real request to GitHub), checks exit code
//           and that no HKCU\Software\vietype key or %LOCALAPPDATA%\vietype folder appeared
//   notice  starts from empty settings, waits 150 s, checks UpdateNotice/UpdateLast appear
//           between 120 and 135 s with no second process, saves corner picture
//   off     sets UpdateCheck = 0, UpdateNotice = 1, UpdateLast = 25 h ago, waits 150 s,
//           checks no second process and settings unchanged
//   check   sets UpdateNotice = 1, UpdateLast = 25 h ago, waits 150 s, checks one second
//           process ran, UpdateResult matches -Latest, UpdateLast is fresh, UpdateTold absent
//           while -Latest is not above the app's version
//   toast   with the app from check still running, posts WM_APP_UPDATE with 9.9.9, checks
//           UpdateResult and UpdateTold, saves corner picture, opens "Giới thiệu" and checks
//           it has three buttons, saves picture
//   click   only when named: after toast, posts NIN_BALLOONUSERCLICK so the browser opens
//           the Releases page
//
// Usage: update-live-test.exe <vietype.exe> <folder for pictures> [latest version]

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

static class UpdateLiveTest
{
    delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc proc, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int l, t, r, b; }

    const string SettingsKey = @"Software\vietype";
    const uint WM_CLOSE = 0x10, WM_KEYDOWN = 0x100;
    const uint WM_APP_TRAY = 0x8001, WM_APP_UPDATE = 0x8006;
    const uint WM_RBUTTONUP = 0x205, NIN_BALLOONUSERCLICK = 0x0405;
    const int VK_UP = 0x26, VK_RETURN = 0x0D;
    const long DayTicks = 864000000000L, HourTicks = 36000000000L;

    static int failures;
    static string outDir;

    static void Check(bool ok, string what)
    {
        if (!ok) failures++;
        Console.WriteLine((ok ? "ok   " : "FAIL ") + what);
    }

    static int Encode(int major, int minor, int patch)
    {
        if (major < 0 || major > 255 || minor < 0 || minor > 255 || patch < 0 || patch > 255) return 0;
        return 0x56000000 | (major << 16) | (minor << 8) | patch;
    }

    static int ParseVersion(string text)
    {
        if (string.IsNullOrEmpty(text)) return 0;
        string s = text.Trim();
        if (s.StartsWith("v")) s = s.Substring(1);
        string[] parts = s.Split('.');
        if (parts.Length < 3 || parts.Length > 4) return 0;
        int a, b, c;
        if (!int.TryParse(parts[0], out a) || !int.TryParse(parts[1], out b) || !int.TryParse(parts[2], out c)) return 0;
        return Encode(a, b, c);
    }

    static string ClassOf(IntPtr h) { var s = new StringBuilder(128); GetClassName(h, s, s.Capacity); return s.ToString(); }
    static string TitleOf(IntPtr h) { var s = new StringBuilder(256); GetWindowText(h, s, s.Capacity); return s.ToString(); }

    static IntPtr Find(int pid, string cls, string title, bool visible)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate (IntPtr h, IntPtr l)
        {
            uint p;
            GetWindowThreadProcessId(h, out p);
            if (p != (uint)pid) return true;
            if (visible && !IsWindowVisible(h)) return true;
            if (ClassOf(h) != cls) return true;
            if (title != null && TitleOf(h) != title) return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    static IntPtr WaitFor(int pid, string cls, string title, bool visible, int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms)
        {
            IntPtr h = Find(pid, cls, title, visible);
            if (h != IntPtr.Zero) return h;
            Thread.Sleep(50);
        }
        return IntPtr.Zero;
    }

    static bool WaitGone(IntPtr h, int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms)
        {
            if (!IsWindow(h) || !IsWindowVisible(h)) return true;
            Thread.Sleep(50);
        }
        return false;
    }

    static void KillAll()
    {
        foreach (Process p in Process.GetProcessesByName("vietype"))
        {
            try { p.Kill(); p.WaitForExit(3000); }
            catch (Exception) { }
        }
    }

    static void StopApp(Process app, IntPtr tray)
    {
        if (app == null) return;
        try
        {
            if (!app.HasExited && tray != IntPtr.Zero)
            {
                PostMessage(tray, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
                app.WaitForExit(4000);
            }
            if (!app.HasExited) { app.Kill(); app.WaitForExit(3000); }
        }
        catch (Exception) { }
        finally { app.Dispose(); }
    }

    static void ClearSettings()
    {
        try { Registry.CurrentUser.DeleteSubKeyTree(SettingsKey, false); }
        catch (Exception) { }
    }

    static bool KeyExists()
    {
        using (RegistryKey k = Registry.CurrentUser.OpenSubKey(SettingsKey)) return k != null;
    }

    static object ReadVal(string name)
    {
        using (RegistryKey k = Registry.CurrentUser.OpenSubKey(SettingsKey))
            return k == null ? null : k.GetValue(name);
    }

    static bool CornerPicture(string name)
    {
        if (string.IsNullOrEmpty(outDir)) return false;
        try
        {
            Directory.CreateDirectory(outDir);
            Rectangle screen = Screen.PrimaryScreen.Bounds;
            const int w = 560, h = 320;
            string path = Path.Combine(outDir, name + ".png");
            using (var bmp = new Bitmap(w, h))
            {
                using (Graphics g = Graphics.FromImage(bmp))
                    g.CopyFromScreen(screen.Right - w, screen.Bottom - h, 0, 0, bmp.Size);
                bmp.Save(path, ImageFormat.Png);
            }
            Console.WriteLine("     {0}.png, {1} x {2} px", name, w, h);
            return true;
        }
        catch (Exception) { return false; }
    }

    static bool Shot(IntPtr h, string name)
    {
        RECT r;
        if (!GetWindowRect(h, out r)) return false;
        int w = r.r - r.l, ht = r.b - r.t;
        if (w <= 0 || ht <= 0 || w > 4000 || ht > 4000) return false;
        using (var bmp = new Bitmap(w, ht, PixelFormat.Format32bppArgb))
        {
            using (Graphics g = Graphics.FromImage(bmp))
            {
                IntPtr dc = g.GetHdc();
                try { PrintWindow(h, dc, 2); }
                finally { g.ReleaseHdc(dc); }
            }
            bmp.Save(Path.Combine(outDir, name + ".png"), ImageFormat.Png);
            Console.WriteLine("     {0}.png, {1} x {2} px", name, w, h);
            return true;
        }
    }

    static List<string> VisibleButtons(IntPtr dlg)
    {
        var list = new List<string>();
        EnumChildWindows(dlg, delegate (IntPtr h, IntPtr l)
        {
            if (IsWindowVisible(h) && ClassOf(h) == "Button")
            {
                string t = TitleOf(h);
                if (!string.IsNullOrEmpty(t)) list.Add(t);
            }
            return true;
        }, IntPtr.Zero);
        return list;
    }

    static void PartChild(string exe, int expectedCode)
    {
        Console.WriteLine("-- child");
        ClearSettings();
        string reportDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "vietype");
        bool hadReportDir = Directory.Exists(reportDir);

        var sw = Stopwatch.StartNew();
        int code = -1;
        bool exited;
        using (Process child = Process.Start(new ProcessStartInfo(exe, "--check-update") { UseShellExecute = false, CreateNoWindow = true }))
        {
            exited = child.WaitForExit(25000);
            if (exited) code = child.ExitCode;
            else { try { child.Kill(); } catch (Exception) { } }
        }
        sw.Stop();
        Console.WriteLine("     child finished in {0} ms, exit 0x{1:X8}", sw.ElapsedMilliseconds, code);
        Check(exited, "child: exited within 25 s");
        Check(code == expectedCode, string.Format("child: exit code 0x{0:X8} equals expected 0x{1:X8}", code, expectedCode));
        Check(!KeyExists(), "child: no HKCU\\Software\\vietype key appeared");
        Check(hadReportDir || !Directory.Exists(reportDir), "child: no %LOCALAPPDATA%\\vietype folder appeared");
    }

    static void PartNotice(string exe)
    {
        Console.WriteLine("-- notice");
        ClearSettings();
        Process app = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
        var sw = Stopwatch.StartNew();
        IntPtr tray = IntPtr.Zero;
        try
        {
            tray = WaitFor(app.Id, "VietypeTrayMessageWindow", null, false, 10000);
            Check(tray != IntPtr.Zero, "notice: app started");
            if (tray == IntPtr.Zero) return;

            bool sawSecond = false;
            bool pictured = false;
            double noticeSec = -1;
            while (sw.ElapsedMilliseconds < 150000)
            {
                foreach (Process p in Process.GetProcessesByName("vietype"))
                {
                    if (p.Id != app.Id) sawSecond = true;
                    p.Dispose();
                }
                if (noticeSec < 0)
                {
                    object n = ReadVal("UpdateNotice");
                    if (n is int && (int)n == 1)
                    {
                        noticeSec = sw.Elapsed.TotalSeconds;
                        Thread.Sleep(400);
                        pictured = CornerPicture("update-notice");
                    }
                }
                Thread.Sleep(50);
            }

            object noticeVal = ReadVal("UpdateNotice");
            object lastVal = ReadVal("UpdateLast");
            object resultVal = ReadVal("UpdateResult");
            long ageSec = lastVal is long ? Math.Abs(DateTime.UtcNow.Ticks - (long)lastVal) / 10000000L : long.MaxValue;
            Console.WriteLine("     notice appeared at {0:F1} s, UpdateLast age {1} s", noticeSec, ageSec);
            Check(noticeVal is int && (int)noticeVal == 1, "notice: UpdateNotice is 1");
            Check(noticeSec >= 120.0 && noticeSec <= 135.0, string.Format("notice: appeared between 120 and 135 s (was {0:F1} s)", noticeSec));
            Check(ageSec < 180, "notice: UpdateLast is under 3 minutes old");
            Check(resultVal == null, "notice: UpdateResult is absent");
            Check(!sawSecond, "notice: no second vietype.exe was ever seen");
            Check(pictured, "notice: picture of screen corner saved");
        }
        finally
        {
            StopApp(app, tray);
            Thread.Sleep(500);
        }
    }

    static void PartOff(string exe)
    {
        Console.WriteLine("-- off");
        ClearSettings();
        long oldLast = DateTime.UtcNow.Ticks - 25 * HourTicks;
        using (RegistryKey k = Registry.CurrentUser.CreateSubKey(SettingsKey))
        {
            k.SetValue("UpdateCheck", 0, RegistryValueKind.DWord);
            k.SetValue("UpdateNotice", 1, RegistryValueKind.DWord);
            k.SetValue("UpdateLast", oldLast, RegistryValueKind.QWord);
        }

        Process app = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
        var sw = Stopwatch.StartNew();
        IntPtr tray = IntPtr.Zero;
        try
        {
            tray = WaitFor(app.Id, "VietypeTrayMessageWindow", null, false, 10000);
            Check(tray != IntPtr.Zero, "off: app started");
            if (tray == IntPtr.Zero) return;

            bool sawSecond = false;
            while (sw.ElapsedMilliseconds < 150000)
            {
                foreach (Process p in Process.GetProcessesByName("vietype"))
                {
                    if (p.Id != app.Id) sawSecond = true;
                    p.Dispose();
                }
                Thread.Sleep(50);
            }

            object onVal = ReadVal("UpdateCheck");
            object noticeVal = ReadVal("UpdateNotice");
            object lastVal = ReadVal("UpdateLast");
            object resultVal = ReadVal("UpdateResult");
            object toldVal = ReadVal("UpdateTold");
            Check(!sawSecond, "off: no second vietype.exe was ever seen");
            Check(onVal is int && (int)onVal == 0, "off: UpdateCheck is still 0");
            Check(noticeVal is int && (int)noticeVal == 1, "off: UpdateNotice is still 1");
            Check(lastVal is long && (long)lastVal == oldLast, "off: UpdateLast is unchanged");
            Check(resultVal == null, "off: UpdateResult is still absent");
            Check(toldVal == null, "off: UpdateTold is still absent");
        }
        finally
        {
            StopApp(app, tray);
            Thread.Sleep(500);
        }
    }

    static Process PartCheck(string exe, int expectedCode, int ownCode, bool keepRunning, out IntPtr tray)
    {
        Console.WriteLine("-- check");
        ClearSettings();
        long oldLast = DateTime.UtcNow.Ticks - 25 * HourTicks;
        using (RegistryKey k = Registry.CurrentUser.CreateSubKey(SettingsKey))
        {
            k.SetValue("UpdateNotice", 1, RegistryValueKind.DWord);
            k.SetValue("UpdateLast", oldLast, RegistryValueKind.QWord);
        }

        Process app = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
        var sw = Stopwatch.StartNew();
        tray = WaitFor(app.Id, "VietypeTrayMessageWindow", null, false, 10000);
        Check(tray != IntPtr.Zero, "check: app started");
        if (tray == IntPtr.Zero) { StopApp(app, IntPtr.Zero); return null; }

        var childPids = new HashSet<int>();
        while (sw.ElapsedMilliseconds < 150000)
        {
            foreach (Process p in Process.GetProcessesByName("vietype"))
            {
                if (p.Id != app.Id) childPids.Add(p.Id);
                p.Dispose();
            }
            Thread.Sleep(50);
        }

        object resultVal = ReadVal("UpdateResult");
        object lastVal = ReadVal("UpdateLast");
        object toldVal = ReadVal("UpdateTold");
        long ageSec = lastVal is long ? Math.Abs(DateTime.UtcNow.Ticks - (long)lastVal) / 10000000L : long.MaxValue;
        Console.WriteLine("     second processes seen: {0}, UpdateResult: {1}, UpdateLast age {2} s",
            childPids.Count, resultVal is int ? string.Format("0x{0:X8}", (int)resultVal) : "<absent>", ageSec);
        Check(childPids.Count == 1, "check: a second vietype.exe was seen once (saw " + childPids.Count + ")");
        Check(resultVal is int && (int)resultVal == expectedCode, "check: UpdateResult equals Encode(Latest)");
        Check(ageSec < 180, "check: UpdateLast is under 3 minutes old");
        if (expectedCode <= ownCode)
            Check(toldVal == null, "check: UpdateTold is absent while Latest is not above build version");

        if (!keepRunning)
        {
            StopApp(app, tray);
            tray = IntPtr.Zero;
            Thread.Sleep(500);
            return null;
        }
        return app;
    }

    static void PartToastAndClick(string exe, Process runningApp, IntPtr runningTray, bool doClick)
    {
        Console.WriteLine("-- toast");
        Process app = runningApp;
        IntPtr tray = runningTray;
        bool startedHere = false;
        if (app == null || tray == IntPtr.Zero || app.HasExited)
        {
            ClearSettings();
            using (RegistryKey k = Registry.CurrentUser.CreateSubKey(SettingsKey))
            {
                k.SetValue("UpdateNotice", 1, RegistryValueKind.DWord);
                k.SetValue("UpdateLast", DateTime.UtcNow.Ticks, RegistryValueKind.QWord);
            }
            app = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
            startedHere = true;
            tray = WaitFor(app.Id, "VietypeTrayMessageWindow", null, false, 10000);
            Check(tray != IntPtr.Zero, "toast: app started");
            if (tray == IntPtr.Zero) { StopApp(app, IntPtr.Zero); return; }
            Thread.Sleep(2000);
        }

        try
        {
            int fakeNew = Encode(9, 9, 9);
            PostMessage(tray, WM_APP_UPDATE, IntPtr.Zero, new IntPtr(fakeNew));
            Thread.Sleep(900);
            Check(CornerPicture("update-toast"), "toast: picture of screen corner saved");

            object resultVal = ReadVal("UpdateResult");
            object toldVal = ReadVal("UpdateTold");
            Check(resultVal is int && (int)resultVal == fakeNew, "toast: UpdateResult is 0x56090909");
            Check(toldVal is int && (int)toldVal == fakeNew, "toast: UpdateTold is 0x56090909");

            // Open "Giới thiệu" through the menu (2nd item from the bottom).
            PostMessage(tray, WM_APP_TRAY, IntPtr.Zero, new IntPtr(WM_RBUTTONUP));
            IntPtr menu = WaitFor(app.Id, "#32768", null, true, 3000);
            Check(menu != IntPtr.Zero, "toast: menu opened");
            if (menu != IntPtr.Zero)
            {
                Thread.Sleep(200);
                for (int i = 0; i < 2; i++) { PostMessage(tray, WM_KEYDOWN, new IntPtr(VK_UP), IntPtr.Zero); Thread.Sleep(80); }
                PostMessage(tray, WM_KEYDOWN, new IntPtr(VK_RETURN), IntPtr.Zero);
            }
            IntPtr about = WaitFor(app.Id, "#32770", "Giới thiệu vietype", true, 3000);
            Check(about != IntPtr.Zero, "toast: \"Giới thiệu\" opened");
            if (about != IntPtr.Zero)
            {
                Thread.Sleep(400);
                List<string> buttons = VisibleButtons(about);
                Console.WriteLine("     about buttons ({0}): {1}", buttons.Count, string.Join(", ", buttons.ToArray()));
                Check(buttons.Count == 3, "toast: \"Giới thiệu\" has three buttons");
                Check(Shot(about, "update-about"), "toast: picture of \"Giới thiệu\" saved");
                PostMessage(about, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
                Check(WaitGone(about, 3000), "toast: \"Giới thiệu\" closed");
            }

            if (doClick)
            {
                Console.WriteLine("-- click");
                PostMessage(tray, WM_APP_TRAY, IntPtr.Zero, new IntPtr(NIN_BALLOONUSERCLICK));
                Thread.Sleep(3000);
                Console.WriteLine("     posted NIN_BALLOONUSERCLICK; close the opened Releases tab");
            }
        }
        finally
        {
            if (startedHere || app != null)
            {
                StopApp(app, tray);
                Thread.Sleep(500);
            }
        }
    }

    [STAThread]
    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length < 2)
        {
            Console.WriteLine("usage: update-live-test.exe <vietype.exe> <folder for pictures> [latest version]");
            return 2;
        }
        if (Process.GetProcessesByName("vietype").Length > 0)
        {
            Console.WriteLine("Stop vietype first. tests\\live.ps1 stops it and starts it again afterwards.");
            return 2;
        }
        string exe = Path.GetFullPath(args[0]);
        outDir = Path.GetFullPath(args[1]);
        string latestArg = args.Length >= 3 ? args[2] : "";
        Directory.CreateDirectory(outDir);

        string partsEnv = Environment.GetEnvironmentVariable("VIETYPE_PARTS");
        var parts = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (string.IsNullOrEmpty(partsEnv))
        {
            foreach (string p in new[] { "child", "notice", "off", "check", "toast" }) parts.Add(p);
        }
        else
        {
            foreach (string p in partsEnv.Split(','))
            {
                string t = p.Trim();
                if (t.Length > 0) parts.Add(t);
            }
        }

        int latestCode = ParseVersion(latestArg);
        if ((parts.Contains("child") || parts.Contains("check")) && latestCode == 0)
        {
            Console.WriteLine("FAIL -Latest <version> is required for child and check parts (e.g. -Latest 0.5.0)");
            return 2;
        }
        int ownCode = ParseVersion(FileVersionInfo.GetVersionInfo(exe).FileVersion);
        Console.WriteLine("vietype at {0} (version code 0x{1:X8}, latest 0x{2:X8})", exe, ownCode, latestCode);

        try
        {
            if (parts.Contains("child")) PartChild(exe, latestCode);
            if (parts.Contains("notice")) PartNotice(exe);
            if (parts.Contains("off")) PartOff(exe);

            Process checkApp = null;
            IntPtr checkTray = IntPtr.Zero;
            bool runToast = parts.Contains("toast") || parts.Contains("click");
            if (parts.Contains("check"))
                checkApp = PartCheck(exe, latestCode, ownCode, runToast, out checkTray);
            if (runToast)
                PartToastAndClick(exe, checkApp, checkTray, parts.Contains("click"));
        }
        finally
        {
            KillAll();
        }

        Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
        return failures == 0 ? 0 : 1;
    }
}
