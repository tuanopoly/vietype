// Live test for the crash handler (roadmap R2). It starts vietype with "--crash-test <kind>",
// which makes the app fail on purpose 10.5 seconds after its start, and checks what a user
// would see and what is on disk afterwards. It types in a small window of its own, which
// takes the keyboard focus. Run it with tests\live.ps1 crash on an idle PC. That script
// moves an existing %LOCALAPPDATA%\vietype\crash.txt out of the way and puts it back.
//
// Before each failure the test types a marked word, "zqxjkw", through the app. The report
// must not hold it.
//
// Kinds, one start of the app each:
//   start    the error comes before the hooks go in: a message with OK, no offer to start
//            again, the app ends with exit code 1
//   ui       the error comes in the window procedure, on the thread that owns the hooks: a
//            message with Yes and No. The test answers No: the app ends with exit code 1.
//   thread   the error comes on another thread: the same message. The test answers Yes: the
//            old copy ends, a new copy runs, types Vietnamese, and is still there 12 s later.
//   task     the error is in a task nobody waits for: a message with OK, the app goes on
//   command  the error is where a menu command runs: a message with OK, the app goes on
// For every kind: the report file exists, every line of it has a known form, it names the
// right place, and it holds no marked word. While the message of a fatal error is open, the
// test's keys come through at once (under 100 ms each) and as plain letters, so no hook
// that nobody answers is left. After a fatal error no vietype process is left, and Windows
// wrote no error entry for vietype.exe in the Application event log.
// With a folder as the second argument the test saves a picture of each message there.
// Usage: crash-test.exe <path to vietype.exe> [folder for pictures] [--now]

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;

static class CrashTest
{
    [StructLayout(LayoutKind.Sequential)]
    struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)]
    struct InputUnion { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)]
    struct INPUT { public uint type; public InputUnion u; }
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize, dwTime; }
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
    delegate bool EnumProc(IntPtr h, IntPtr l);

    [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc fn, IntPtr l);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr dlg, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);

    const string Keys = "tieengs ", Right = "tiếng ", Mark = "zqxjkw";
    // A message box with only an OK button gives that button the ID of Cancel (2), so that
    // Escape closes it, and it ignores a command for IDOK (1).
    const int IDOKBUTTON = 2, IDYES = 6, IDNO = 7, TextId = 0xFFFF;

    static int failures;
    static Form stage;
    static TextBox box;
    static string pictures;
    static readonly string report = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "vietype", "crash.txt");

    static void Fail(string what) { failures++; Console.WriteLine("FAIL " + what); }

    static double IdleSeconds()
    {
        var info = new LASTINPUTINFO { cbSize = 8 };
        GetLastInputInfo(ref info);
        return unchecked((uint)Environment.TickCount - info.dwTime) / 1000.0;
    }

    static void Pump(int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms) { Application.DoEvents(); Thread.Sleep(2); }
    }

    static bool TakeFocus()
    {
        uint pid;
        uint other = GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        uint me = GetCurrentThreadId();
        if (other != 0 && other != me) AttachThreadInput(me, other, true);
        SetForegroundWindow(stage.Handle);
        stage.Activate();
        if (other != 0 && other != me) AttachThreadInput(me, other, false);
        box.Focus();
        Pump(300);
        return GetForegroundWindow() == stage.Handle && box.Focused;
    }

    static long longestKey;

    static void Key(ushort vk, bool up)
    {
        var i = new INPUT { type = 1 };
        i.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u };
        long t = Stopwatch.GetTimestamp();
        if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1)
            Console.WriteLine("note Windows did not take the test's key 0x{0:X2}", vk);
        long ms = (Stopwatch.GetTimestamp() - t) * 1000 / Stopwatch.Frequency;
        if (ms > longestKey) longestKey = ms;
    }

    static string Type(string keys)
    {
        box.Text = "";
        Pump(30);
        longestKey = 0;
        foreach (char c in keys)
        {
            ushort vk = c == ' ' ? (ushort)0x20 : (ushort)char.ToUpperInvariant(c);
            Key(vk, false); Pump(15);
            Key(vk, true); Pump(15);
        }
        Pump(200);
        return box.Text;
    }

    // The message box of the given process: a visible dialog window.
    static IntPtr FindBox(int pid)
    {
        IntPtr found = IntPtr.Zero;
        var cls = new StringBuilder(64);
        EnumWindows(delegate (IntPtr h, IntPtr l)
        {
            uint p;
            GetWindowThreadProcessId(h, out p);
            if (p != (uint)pid || !IsWindowVisible(h)) return true;
            cls.Length = 0;
            GetClassName(h, cls, cls.Capacity);
            if (cls.ToString() != "#32770") return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    static IntPtr WaitBox(int pid, int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms)
        {
            IntPtr h = FindBox(pid);
            if (h != IntPtr.Zero) { Pump(400); return h; }
            Pump(100);
        }
        return IntPtr.Zero;
    }

    static string BoxText(IntPtr dlg)
    {
        var s = new StringBuilder(4096);
        GetWindowText(GetDlgItem(dlg, TextId), s, s.Capacity);
        return s.ToString();
    }

    static void Picture(IntPtr dlg, string name)
    {
        if (pictures == null) return;
        RECT r;
        if (!GetWindowRect(dlg, out r) || r.Right <= r.Left || r.Bottom <= r.Top) return;
        using (var bmp = new Bitmap(r.Right - r.Left, r.Bottom - r.Top))
        {
            using (Graphics g = Graphics.FromImage(bmp)) g.CopyFromScreen(r.Left, r.Top, 0, 0, bmp.Size);
            bmp.Save(Path.Combine(pictures, "crash-" + name + ".png"), ImageFormat.Png);
        }
    }

    const string Name = @"[A-Za-z0-9._+<>`$|,?-]+";
    static readonly Regex[] Lines =
    {
        new Regex(@"^vietype crash report$"),
        new Regex(@"^version: \d+\.\d+\.\d+$"),
        new Regex(@"^windows: 10\.0\.\d+\.\d+, (64|32)-bit, (64|32)-bit process$"),
        new Regex(@"^time: \d{4}-\d\d-\d\d \d\d:\d\d:\d\d UTC$"),
        new Regex(@"^ran: \d+ s$"),
        new Regex(@"^where: (start|ui thread|another thread|task|menu command|shortcut editor)$"),
        new Regex(@"^ends the app: (yes|no)$"),
        new Regex(@"^(error|caused by): " + Name + @", code 0x[0-9a-f]{8}(, win32 -?\d+)?$"),
        new Regex(@"^  at " + Name + @"( \+0x[0-9a-f]+)?$"),
        new Regex(@"^  \(no stack\)$"),
        new Regex(@"^  \(\d+ more\)$"),
    };

    // The report on disk: its form, its place line, and no marked word.
    static void CheckReport(string kind, string where, bool ends, DateTime since)
    {
        if (!File.Exists(report)) { Fail(kind + ": no report at " + report); return; }
        if (File.GetLastWriteTimeUtc(report) < since.AddSeconds(-2)) { Fail(kind + ": the report is older than this run"); return; }
        byte[] bytes = File.ReadAllBytes(report);
        if (bytes.Length > 6100) Fail(kind + ": the report has " + bytes.Length + " bytes, more than 6,100");
        foreach (byte b in bytes)
            if (b != 13 && b != 10 && (b < 32 || b > 126)) { Fail(kind + ": the report holds a byte outside printable ASCII"); break; }
        string text = Encoding.ASCII.GetString(bytes);
        if (text.IndexOf("zqxj", StringComparison.OrdinalIgnoreCase) >= 0) Fail(kind + ": the report holds the marked word");
        if (text.IndexOf("tieeng", StringComparison.OrdinalIgnoreCase) >= 0) Fail(kind + ": the report holds typed keys");
        string[] lines = text.Split(new[] { "\r\n" }, StringSplitOptions.None);
        for (int i = 0; i < lines.Length; i++)
        {
            if (lines[i].Length == 0 && i == lines.Length - 1) continue;
            bool ok = false;
            foreach (Regex r in Lines) if (r.IsMatch(lines[i])) ok = true;
            if (!ok) { Fail(kind + ": a report line of no known form: \"" + lines[i] + "\""); break; }
        }
        if (!text.Contains("\r\nwhere: " + where + "\r\n")) Fail(kind + ": the report does not say \"where: " + where + "\"");
        if (!text.Contains("\r\nends the app: " + (ends ? "yes" : "no") + "\r\n")) Fail(kind + ": wrong \"ends the app\" line");
        if (!text.Contains("\r\nerror: System.InvalidOperationException, code 0x80131509\r\n") &&
            !text.Contains("\r\nerror: Rust.Panic, code 0x80131509\r\n") &&
            !(kind == "task" && text.Contains("\r\nerror: System.AggregateException, code 0x")))
            Fail(kind + ": the report does not name the error");
        if (!text.Contains("  at Vietype.") && !text.Contains("  at vietype."))
            Fail(kind + ": the report names no method of the app");
        Console.WriteLine("   report: {0} bytes, {1} lines", bytes.Length, lines.Length - 1);
    }

    static bool Gone(Process p, int ms)
    {
        return p.WaitForExit(ms);
    }

    static void KillAll()
    {
        foreach (Process p in Process.GetProcessesByName("vietype")) { try { p.Kill(); p.WaitForExit(3000); } catch (Exception) { } }
    }

    static void Kind(string exe, string kind)
    {
        bool fatal = kind == "start" || kind == "ui" || kind == "thread";
        bool offer = kind == "ui" || kind == "thread";
        string where = kind == "start" ? "start" : kind == "ui" ? "ui thread" : kind == "thread" ? "another thread"
            : kind == "task" ? "task" : "menu command";
        try { if (File.Exists(report)) File.Delete(report); } catch (Exception) { }
        DateTime since = DateTime.UtcNow;
        Process v = Process.Start(new ProcessStartInfo(exe, "--crash-test " + kind) { UseShellExecute = false });
        Console.WriteLine("-- {0}: started process {1}", kind, v.Id);
        try
        {
            if (kind != "start")
            {
                Pump(3000);
                if (!TakeFocus()) { Fail(kind + ": Windows did not give the test window the focus"); return; }
                string before = Type(Keys);
                if (before != Right) Fail(kind + ": before the error, \"" + Keys + "\" gave \"" + before + "\"");
                Type(Mark + " ");
            }
            IntPtr dlg = WaitBox(v.Id, kind == "start" ? 8000 : 14000);
            if (dlg == IntPtr.Zero) { Fail(kind + ": no message showed up"); return; }
            string text = BoxText(dlg);
            Picture(dlg, kind);
            bool yes = GetDlgItem(dlg, IDYES) != IntPtr.Zero, no = GetDlgItem(dlg, IDNO) != IntPtr.Zero, ok = !yes && !no && GetDlgItem(dlg, IDOKBUTTON) != IntPtr.Zero;
            Console.WriteLine("   message: {0} characters, buttons:{1}{2}{3}", text.Length, yes ? " Yes" : "", no ? " No" : "", ok ? " OK" : "");
            string first = kind == "start" ? "vietype không chạy được." : fatal ? "vietype gặp lỗi và phải dừng lại." : "vietype gặp một lỗi nhưng vẫn đang chạy.";
            if (!text.StartsWith(first)) Fail(kind + ": the message does not start with \"" + first + "\"");
            if (!text.Contains(report)) Fail(kind + ": the message does not name the report file");
            if (!text.Contains("Nó không chứa phím hay chữ bạn đã gõ.")) Fail(kind + ": the message does not say what the report leaves out");
            if (text.IndexOf("zqxj", StringComparison.OrdinalIgnoreCase) >= 0 || text.Contains("InvalidOperation")) Fail(kind + ": the message holds text of the error");
            if (offer != (yes && no) || offer == ok) Fail(kind + ": wrong buttons");
            if (offer != text.Contains("Mở lại vietype ngay bây giờ?")) Fail(kind + ": wrong offer to start again");
            CheckReport(kind, where, fatal, since);

            if (kind != "start")
            {
                if (!TakeFocus()) { Fail(kind + ": no focus for the typing check with the message open"); }
                else
                {
                    string during = Type(Keys);
                    Console.WriteLine("   with the message open: \"{0}\" gave \"{1}\", the longest wait for one key was {2} ms", Keys, during, longestKey);
                    if (fatal && during != Keys) Fail(kind + ": after a fatal error the keys must come out as typed");
                    if (!fatal && during != Right) Fail(kind + ": after an error that does not end the app, typing must still give Vietnamese");
                    if (longestKey >= 100) Fail(kind + ": a key waited " + longestKey + " ms, so a hook that nobody answers is in place");
                }
            }

            if (!fatal)
            {
                PostMessage(dlg, 0x0111, new IntPtr(IDOKBUTTON), IntPtr.Zero);
                Pump(800);
                if (v.HasExited) Fail(kind + ": the app ended");
                else if (TakeFocus() && Type(Keys) != Right) Fail(kind + ": after the message, typing does not give Vietnamese");
                return;
            }
            if (kind == "thread")
            {
                PostMessage(dlg, 0x0111, new IntPtr(IDYES), IntPtr.Zero);
                if (!Gone(v, 5000)) { Fail(kind + ": the old copy did not end after Yes"); return; }
                Process fresh = null;
                var sw = Stopwatch.StartNew();
                while (fresh == null && sw.ElapsedMilliseconds < 6000)
                {
                    Pump(200);
                    foreach (Process p in Process.GetProcessesByName("vietype")) if (p.Id != v.Id) fresh = p;
                }
                if (fresh == null) { Fail(kind + ": no new copy after Yes"); return; }
                Pump(2500);
                if (TakeFocus() && Type(Keys) != Right) Fail(kind + ": the new copy does not type Vietnamese");
                Pump(12000);
                if (fresh.HasExited) Fail(kind + ": the new copy ended, so it took over the test switch");
                if (FindBox(fresh.Id) != IntPtr.Zero) Fail(kind + ": the new copy shows a message");
                Console.WriteLine("   the new copy, process {0}, types Vietnamese and runs 15 s after its start", fresh.Id);
            }
            else
            {
                PostMessage(dlg, 0x0111, new IntPtr(kind == "start" ? IDOKBUTTON : IDNO), IntPtr.Zero);
                if (!Gone(v, 5000)) { Fail(kind + ": the app did not end after the message"); return; }
                Pump(500);
                if (Process.GetProcessesByName("vietype").Length > 0) Fail(kind + ": a vietype process is left");
            }
            if (v.HasExited && v.ExitCode != 1) Fail(kind + ": exit code " + v.ExitCode + ", expected 1");
        }
        finally
        {
            KillAll();
            Pump(500);
        }
    }

    // Windows Error Reporting and the .NET runtime write here when a process dies on an
    // error that nobody handled. The app must end by itself before that.
    static void CheckEventLog(DateTime since)
    {
        try
        {
            int hits = 0;
            using (var log = new EventLog("Application"))
            {
                for (int i = log.Entries.Count - 1; i >= 0 && i >= log.Entries.Count - 400; i--)
                {
                    EventLogEntry e = log.Entries[i];
                    if (e.TimeGenerated.ToUniversalTime() < since) break;
                    if (e.Source != "Application Error" && e.Source != ".NET Runtime" && e.Source != "Windows Error Reporting") continue;
                    if (e.Message != null && e.Message.IndexOf("vietype", StringComparison.OrdinalIgnoreCase) >= 0) hits++;
                }
            }
            Console.WriteLine("-- event log: {0} error entries for vietype since the start of the test", hits);
            if (hits > 0) Fail("Windows wrote " + hits + " error entries for vietype: an error got past the handler");
        }
        catch (Exception ex)
        {
            Console.WriteLine("note the Application event log could not be read ({0}), so that check did not run", ex.GetType().Name);
        }
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length < 1) { Console.WriteLine("usage: crash-test.exe <vietype.exe> [folder for pictures] [--now]"); return 2; }
        if (Process.GetProcessesByName("vietype").Length > 0) { Console.WriteLine("Stop vietype first. tests\\live.ps1 stops it and starts it again afterwards."); return 2; }
        bool now = false;
        for (int i = 1; i < args.Length; i++)
        {
            if (args[i] == "--now") now = true;
            else if (args[i].Length > 0) pictures = args[i];
        }
        if (pictures != null) Directory.CreateDirectory(pictures);
        if (!now)
        {
            var quiet = Stopwatch.StartNew();
            while (IdleSeconds() < 15)
            {
                if (quiet.Elapsed.TotalMinutes > 10) { Console.WriteLine("The keyboard or mouse was in use for 10 minutes. Not run."); return 2; }
                Thread.Sleep(500);
            }
        }
        DateTime since = DateTime.UtcNow;
        Console.WriteLine("vietype at {0}", args[0]);
        try
        {
            stage = new Form { Text = "vietype crash test", Width = 360, Height = 110, TopMost = true, ShowInTaskbar = false, StartPosition = FormStartPosition.Manual, Left = 40, Top = 40 };
            box = new TextBox { Left = 12, Top = 16, Width = 320 };
            stage.Controls.Add(box);
            stage.Show();
            Pump(300);
            string parts = Environment.GetEnvironmentVariable("VIETYPE_PARTS");
            var kinds = new List<string>(string.IsNullOrEmpty(parts) ? new[] { "start", "ui", "thread", "task", "command" } : parts.Split(','));
            foreach (string kind in kinds) Kind(args[0], kind);
            CheckEventLog(since);
        }
        finally
        {
            if (stage != null) stage.Close();
            KillAll();
        }
        Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
        return failures == 0 ? 0 : 1;
    }
}
