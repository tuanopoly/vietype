// Live test for the hook check (roadmap R1). It makes Windows remove vietype's hooks the way
// a real stall does, and measures how long it takes until typing gives Vietnamese again.
// It types in a small window of its own, which takes the keyboard focus for the whole run,
// and it clicks inside that window. Run it with tests\live.ps1 hookloss on an idle PC.
//
// How it removes the hooks: it suspends the thread of vietype that owns them
// (SuspendThread, from outside, with no test code in the app) and sends 14 key events of a
// key that types nothing. Windows waits for the hook each time, counts each wait as a late
// answer, and removes a hook at the eleventh (measured on Windows 11 build 26300 in
// scratch\2026-12-05-r1r2). Then the thread runs again.
//
// Parts:
//   before  typing gives Vietnamese, and the app answers the count question with 0 and 0
//   short   the thread stands still for about 0.7 s. Windows removes the hook when the next
//           key comes. The check sees keys that no hook saw at two ticks in a row.
//   long    the thread stands still for 2.6 s. The check's own timer comes late, so the
//           hooks go in again before the next key.
//   mouse   after a reinstall, a click still ends the word and cancels a pending toggle
//   again   the new hooks can be lost and found a second time
//   tone    a delayed event or timer preserves the word, a real focus change ends it
// Each part prints the time from the moment the thread ran again to the first word that came
// out right, and the time at which the app said that it put the hooks in.
//
// With VIETYPE_PARTS=control the test expects the opposite: after the same stall the word
// stays wrong for 10 seconds. Run it that way on a build with no check (v0.4.8). It shows
// that the test's way of removing the hooks works, so a pass of the normal run means that
// the check did the repair.
// Usage: hook-loss-test.exe <path to vietype.exe> [--now]   (--now skips the wait for an idle PC)

using System;
using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

static class HookLossTest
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

    [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, IntPtr w, IntPtr l, uint flags, uint ms, out IntPtr result);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenThread(uint access, bool inherit, uint id);
    [DllImport("kernel32.dll", SetLastError = true)] static extern int SuspendThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError = true)] static extern int ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern void NotifyWinEvent(uint evt, IntPtr window, int obj, int child);

    const uint WM_APP_HOOKS = 0x8004;       // TrayApp.WM_APP_HOOKS
    const ushort QuietKey = 0xE8;           // a key code that no layout uses
    const int KillKeys = 14;                // Windows removes a hook at the eleventh late answer
    const string Keys = "tieengs ", Right = "tiếng ";

    static int failures;
    static Form stage;
    static TextBox box;
    static IntPtr appWindow;
    static uint appThread;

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

    sealed class LostFocus : Exception { }

    static void RequireFocus()
    {
        if (GetForegroundWindow() != stage.Handle || !box.Focused) throw new LostFocus();
    }

    // Returns the time the call took. With a hook whose thread stands still that is the
    // time Windows waited for it.
    static long Key(ushort vk, bool up)
    {
        if (!up || vk == QuietKey) RequireFocus();
        var i = new INPUT { type = 1 };
        i.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u };
        long t = Stopwatch.GetTimestamp();
        if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1)
            Console.WriteLine("note Windows did not take the test's key 0x{0:X2}", vk);
        return (Stopwatch.GetTimestamp() - t) * 1000 / Stopwatch.Frequency;
    }

    static void TypeKeys(string keys)
    {
        foreach (char c in keys)
        {
            ushort vk = c == ' ' ? (ushort)0x20 : (ushort)char.ToUpperInvariant(c);
            Key(vk, false); Pump(15);
            Key(vk, true); Pump(15);
        }
        Pump(200);
    }

    // Types the word into the empty box and returns what the box shows.
    static string Word()
    {
        box.Text = "";
        Pump(30);
        TypeKeys(Keys);
        return box.Text;
    }

    // A click on the right half of the box, where no text is.
    static void Click()
    {
        RequireFocus();
        Point saved = Cursor.Position;
        Point p = box.PointToScreen(new Point(box.ClientSize.Width * 3 / 4, box.ClientSize.Height / 2));
        IntPtr target = WindowFromPoint(p);
        if (target != box.Handle)
        {
            string cause = target == IntPtr.Zero ? "no visible window" :
                           target == stage.Handle ? "test window frame" : "another window";
            throw new InvalidOperationException("mouse target was over " + cause + ", stopped before moving the pointer");
        }
        // PointToScreen can refer to a secondary display. Absolute mouse
        // input without MOUSEEVENTF_VIRTUALDESK uses the primary display.
        Cursor.Position = p;
        try
        {
            // A recovering mouse hook can still be processing the move.
            var wait = Stopwatch.StartNew();
            do
            {
                Pump(20);
                RequireFocus();
            }
            while (Cursor.Position == saved && saved != p && wait.ElapsedMilliseconds < 500);
            RequireFocus();
            Point actual = Cursor.Position;
            if (actual != p || WindowFromPoint(actual) != box.Handle)
                throw new InvalidOperationException(actual == saved
                    ? "pointer did not move to the test field, stopped before clicking"
                    : "pointer left the test target, stopped before clicking");
            var click = new INPUT[2];
            click[0].u.mi.dwFlags = 0x0002;
            click[1].u.mi.dwFlags = 0x0004;
            if (SendInput(2, click, Marshal.SizeOf(typeof(INPUT))) != 2)
                throw new InvalidOperationException("Windows did not accept the test click.");
        }
        finally
        {
            if (Cursor.Position == p) Cursor.Position = saved;
        }
        Pump(150);
        RequireFocus();
    }

    // How often the app put its hooks in again, and how often an old hook was gone. -1 when
    // the app does not answer in half a second. A build with no check answers 0.
    static bool Counts(out int reinstalls, out int removed)
    {
        IntPtr r;
        bool ok = SendMessageTimeout(appWindow, WM_APP_HOOKS, IntPtr.Zero, IntPtr.Zero, 2, 500, out r) != IntPtr.Zero;
        int v = ok ? r.ToInt32() : -1;
        reinstalls = ok ? v & 0x7FFF : -1;
        removed = ok ? (v >> 16) & 0x7FFF : -1;
        return ok;
    }

    // Stops the thread that owns the hooks, sends the keys, keeps the thread stopped until
    // holdMs have passed, and lets it run again. Returns the time it stood still.
    static long Stall(int holdMs, out long longestKey)
    {
        longestKey = 0;
        IntPtr thread = OpenThread(0x0002, false, appThread); // THREAD_SUSPEND_RESUME
        if (thread == IntPtr.Zero) { Fail("OpenThread failed, error " + Marshal.GetLastWin32Error()); return -1; }
        var sw = Stopwatch.StartNew();
        try
        {
            if (SuspendThread(thread) == -1) { Fail("SuspendThread failed, error " + Marshal.GetLastWin32Error()); return -1; }
            for (int i = 0; i < KillKeys; i++)
            {
                long ms = Key(QuietKey, true);
                if (ms > longestKey) longestKey = ms;
            }
            while (sw.ElapsedMilliseconds < holdMs) Thread.Sleep(5);
        }
        finally
        {
            ResumeThread(thread);
            CloseHandle(thread);
        }
        return sw.ElapsedMilliseconds;
    }

    // One loss and one repair. Returns the time to the first right word, or -1.
    static long LoseAndFind(string name, int holdMs, long limitMs)
    {
        int before, gone, now, goneNow;
        Counts(out before, out gone);
        long longest;
        long stood = Stall(holdMs, out longest);
        if (stood < 0) return -1;
        var sw = Stopwatch.StartNew();
        long reinstallAt = -1, rightAt = -1;
        int wrong = 0;
        string last = "";
        while (sw.ElapsedMilliseconds < 10000)
        {
            if (reinstallAt < 0 && Counts(out now, out goneNow) && now > before) reinstallAt = sw.ElapsedMilliseconds;
            long started = sw.ElapsedMilliseconds;
            last = Word();
            if (last == Right) { rightAt = started; break; }
            wrong++;
        }
        Counts(out now, out goneNow);
        if (reinstallAt < 0 && now > before) reinstallAt = sw.ElapsedMilliseconds;
        Console.WriteLine("-- {0}: the thread stood still for {1} ms, the longest wait for one key was {2} ms", name, stood, longest);
        Console.WriteLine("   hooks went in again: {0}, old hook gone: {1}, the app said so by {2} ms", now - before, goneNow - gone, reinstallAt);
        if (rightAt < 0) { Fail(name + ": no Vietnamese for 10 s after the stall, the box showed \"" + last + "\""); return -1; }
        Console.WriteLine("   typing gave Vietnamese again in a word started {0} ms after the thread ran again ({1} wrong word(s) before it)", rightAt, wrong);
        if (rightAt > limitMs) Fail(name + ": that is later than the limit of " + limitMs + " ms");
        if (now - before < 1) Fail(name + ": the app did not count a reinstall");
        return rightAt;
    }

    // Discarding the word between â and y makes the final j tone the y.
    static void ToneAfter(string label, Action interrupt, string expected)
    {
        RequireFocus();
        box.Text = "";
        TypeKeys("em zaa");
        if (box.Text != "em zâ") { Fail(label + ": test prefix failed"); return; }
        interrupt();
        Pump(150);
        RequireFocus();
        TypeKeys("yj ");
        Console.WriteLine("-- {0} gave \"{1}\"", label, box.Text);
        if (box.Text != expected) Fail(label + ": expected \"" + expected + "\"");
    }

    static void ToneTests()
    {
        const uint Foreground = 3;
        using (var other = new Form { Text = "vietype second test window", ShowInTaskbar = false })
        {
            // Only the event arrives. The window with the caret never changes.
            ToneAfter("stale foreground event", () => NotifyWinEvent(Foreground, other.Handle, 0, 0), "em zậy ");
            // A real trip away and back must clear the old word, even with no keys in between.
            ToneAfter("real focus change", () => {
                other.Show();
                other.Activate();
                Pump(300);
                if (GetForegroundWindow() != other.Handle) throw new LostFocus();
                other.Hide();
                if (!TakeFocus()) throw new LostFocus();
                // WinForms can select the whole field on reactivation.
                box.Select(box.TextLength, 0);
            }, "em zâỵ ");
        }
        int before, gone, after;
        if (!Counts(out before, out gone)) { Fail("missing hook count before idle stall"); return; }
        ToneAfter("late timer without missed keys", () => {
            IntPtr thread = OpenThread(2, false, appThread);
            if (thread == IntPtr.Zero) throw new InvalidOperationException("could not open hook thread");
            try
            {
                if (SuspendThread(thread) == -1) throw new InvalidOperationException("could not pause hook thread");
                try { Pump(1800); }
                finally { ResumeThread(thread); }
            }
            finally { CloseHandle(thread); }
            Pump(300);
        }, "em zậy ");
        if (!Counts(out after, out gone) || after <= before) Fail("late timer did not reinstall the hooks");
    }

    static int Main(string[] args)
    {
        SetProcessDPIAware();
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length < 1) { Console.WriteLine("usage: hook-loss-test.exe <vietype.exe> [--now]"); return 2; }
        if (Process.GetProcessesByName("vietype").Length > 0) { Console.WriteLine("Stop vietype first. tests\\live.ps1 stops it and starts it again afterwards."); return 2; }
        bool control = Environment.GetEnvironmentVariable("VIETYPE_PARTS") == "control";
        if (args.Length < 2 || args[1] != "--now")
        {
            var quiet = Stopwatch.StartNew();
            while (IdleSeconds() < 15)
            {
                if (quiet.Elapsed.TotalMinutes > 10) { Console.WriteLine("The keyboard or mouse was in use for 10 minutes. Not run."); return 2; }
                Thread.Sleep(500);
            }
        }

        Process v = null;
        try
        {
            v = Process.Start(args[0]);
            var wait = Stopwatch.StartNew();
            while (appWindow == IntPtr.Zero && wait.ElapsedMilliseconds < 8000)
            {
                Pump(100);
                IntPtr w = IntPtr.Zero;
                while ((w = FindWindowEx(IntPtr.Zero, w, "VietypeTrayMessageWindow", null)) != IntPtr.Zero)
                {
                    uint pid;
                    uint tid = GetWindowThreadProcessId(w, out pid);
                    if (pid == (uint)v.Id) { appWindow = w; appThread = tid; break; }
                }
            }
            if (appWindow == IntPtr.Zero) { Console.WriteLine("FAIL vietype's window did not show up in 8 s. Not run."); return 1; }
            Pump(1500); // the hooks go in as the last step of the start
            Console.WriteLine("vietype at {0}, process {1}, hook thread {2}", args[0], v.Id, appThread);

            // CenterScreen can use a secondary monitor with a different DPI.
            // Keep the client area large enough even with a tall title bar.
            stage = new Form { Text = "vietype hook loss test", ClientSize = new Size(380, 120),
                TopMost = true, ShowInTaskbar = false, StartPosition = FormStartPosition.Manual };
            Rectangle area = Screen.PrimaryScreen.WorkingArea;
            stage.Location = new Point(area.Left + (area.Width - stage.Width) / 2,
                                       area.Top + (area.Height - stage.Height) / 2);
            box = new TextBox { Left = 20, Top = 35, Width = 340, AutoSize = false, Height = 48 };
            stage.Controls.Add(box);
            stage.Show();
            Pump(300);
            if (!TakeFocus()) { Console.WriteLine("FAIL Windows did not give the test window the focus. Not run."); return 1; }

            string got = Word();
            if (got != Right) { Console.WriteLine("FAIL before: \"{0}\" gave \"{1}\", expected \"{2}\". Not run.", Keys, got, Right); return 1; }
            int n, gone;
            bool answers = Counts(out n, out gone);
            Console.WriteLine("-- before: typing gives Vietnamese, count answer: {0} reinstalls, {1} gone", n, gone);

            if (control)
            {
                long longest;
                long stood = Stall(0, out longest);
                var sw = Stopwatch.StartNew();
                int right = 0, words = 0;
                while (sw.ElapsedMilliseconds < 10000) { words++; if (Word() == Right) right++; }
                Console.WriteLine("-- control: the thread stood still for {0} ms, then {1} of {2} words in 10 s came out as Vietnamese", stood, right, words);
                if (right > 0) Fail("control: this build types Vietnamese after the stall, so the stall did not remove its hook, or the build has a check");
                else Console.WriteLine("note control passed: with no check, the hook stays lost after this stall");
            }
            else
            {
                if (!answers || n != 0 || gone != 0) Fail("before: expected the count answer 0 and 0");
                // short: the timer may or may not come late, so the check needs keys that no
                // hook saw at two ticks, one second apart, and one word is about 0.4 s.
                LoseAndFind("short", 0, 4000);
                // long: the timer comes late and the hooks go in before the first key.
                LoseAndFind("long", 2600, 1000);

                box.Text = "";
                Pump(30);
                TypeKeys("tieen");
                Click();
                TypeKeys("gs ");
                got = box.Text;
                Console.WriteLine("-- mouse: \"tieen\", a click, \"gs \" gave \"{0}\"", got);
                if (got != "tiêngs ") Fail("mouse: expected \"tiêngs \": the click did not end the word, so the mouse hook is not in");

                // A Ctrl+Shift click is a selection gesture, not a language toggle.
                Key(0x11, false);
                try
                {
                    Pump(30);
                    Key(0x10, false);
                    try { Pump(30); Click(); }
                    finally { Key(0x10, true); }
                }
                finally { Key(0x11, true); }
                Pump(200);
                got = Word();
                Console.WriteLine("-- Ctrl+Shift click: \"{0}\" gave \"{1}\"", Keys, got);
                if (got != Right) Fail("mouse: a Ctrl+Shift click changed the typing mode");

                LoseAndFind("again", 0, 4000);
                Counts(out n, out gone);
                Console.WriteLine("-- at the end: {0} reinstalls, {1} with an old hook gone", n, gone);
                if (n < 3) Fail("expected at least 3 reinstalls in this run");
                ToneTests();
                if (v.HasExited) Fail("vietype ended during the test");
            }
        }
        catch (LostFocus)
        {
            Fail("stopped because the test window lost focus");
        }
        catch (InvalidOperationException ex) { Fail(ex.Message); }
        finally
        {
            if (stage != null) stage.Close();
            if (v != null && !v.HasExited) { try { v.Kill(); } catch (Exception) { } }
        }
        Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
        return failures == 0 ? 0 : 1;
    }
}
