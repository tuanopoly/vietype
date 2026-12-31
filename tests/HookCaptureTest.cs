// End-to-end test. It types in small windows of its own, which take the keyboard focus for
// the whole run. Run it with build\vietype.exe NOT running.
// It installs its own low-level keyboard hook first, then starts vietype, so Windows calls
// vietype's hook first and this one second. This hook sees every key vietype passes on or
// sends, rebuilds the text an editor would show, and swallows letters, digits, space,
// Backspace and Escape so they never reach the focused window. Shift and Ctrl pass through,
// because vietype reads their state with GetAsyncKeyState.
// The last part opens a small window with a normal box and a password box, to check that
// a password box is left alone. Then it
// opens tests\password-page.html in Edge and in Chrome, each with a throwaway profile in
// the temp folder, and checks the password box of a real web page the same way.
// A second hook goes in after vietype has started, so Windows calls it before vietype's. It
// only counts the test's own key events. On this PC Windows now and then takes a key from
// SendInput and gives it to no hook at all (3 of 11 runs lost a key on 2026-12-04).
// A case in which the counting hook missed a key runs once more, and the output says so.
// Real typing during the run lands in the capture and fails cases at random, so the test
// first waits until nobody has touched the keyboard or mouse for 15 seconds.
// Usage: hook-capture-test.exe <path to vietype.exe> [--now]   (--now skips that wait)

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

static class HookCaptureTest
{
    [StructLayout(LayoutKind.Sequential)]
    struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)]
    struct InputUnion { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)]
    struct INPUT { public uint type; public InputUnion u; }

    delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] static extern IntPtr SetWindowsHookEx(int id, HookProc fn, IntPtr mod, uint tid);
    [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr h, int code, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandle(string name);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize, dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);

    static double IdleSeconds()
    {
        var info = new LASTINPUTINFO { cbSize = 8 };
        GetLastInputInfo(ref info);
        return unchecked((uint)Environment.TickCount - info.dwTime) / 1000.0;
    }

    // The title of the window in front. The test page writes its state there.
    static string FrontTitle()
    {
        var s = new StringBuilder(256);
        GetWindowText(GetForegroundWindow(), s, s.Capacity);
        return s.ToString();
    }

    static bool WaitTitle(string part, int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms)
        {
            if (FrontTitle().IndexOf(part, StringComparison.Ordinal) >= 0) return true;
            Pump(50);
        }
        return false;
    }

    static void Fail(string what)
    {
        failures++;
        Console.WriteLine("FAIL " + what);
    }

    // Opens the test page in a Chromium browser and types into its two boxes. The page
    // moves the focus when it gets F9 (at once) or F8 (1.5 seconds later).
    static void BrowserPart(string name, string exe, string page)
    {
        if (!File.Exists(exe)) { Console.WriteLine("skip {0}: not installed", name); return; }
        string profile = Path.Combine(Path.GetTempPath(), "vietype-test-" + name.ToLowerInvariant());
        Process browser = null;
        try
        {
            string url = new Uri(page).AbsoluteUri;
            browser = Process.Start(new ProcessStartInfo(exe,
                "--user-data-dir=\"" + profile + "\" --no-first-run --no-default-browser-check --disable-sync " +
                "--window-size=560,420 --app=" + url) { UseShellExecute = false });
            if (!WaitTitle("vietype-test|t|", 25000))
            {
                Fail(name + ": the test page did not come to the front, so this part did not run");
                return;
            }
            Pump(600);
            Console.WriteLine("-- {0}: normal box of a web page", name);
            Case("tooi ", "tôi ");
            Case("anh test thwr ", "anh test thử ");

            Tap(0x78); // F9
            if (!WaitTitle("vietype-test|p|", 5000)) { Fail(name + ": the page did not move to its password box"); return; }
            Console.WriteLine("-- {0}: password box of a web page", name);
            Case("tooi ", "tooi ");
            Case("toois", "toois");
            Case("ko ", "ko ");
            Case("Password123", "Password123");
            Case("aa<aw", "aaw"); // Backspace is left alone too

            Tap(0x78);
            if (!WaitTitle("vietype-test|t|", 5000)) { Fail(name + ": the page did not move back to its normal box"); return; }
            Console.WriteLine("-- {0}: normal box again", name);
            Case("tooi ", "tôi ");

            // The page moves to the password box by itself, with no key or click at that moment.
            Tap(0x1B);
            Pump(50);
            text.Length = 0;
            Tap(0x77); // F8
            TypeKeys("tooi ");
            if (!WaitTitle("vietype-test|p|", 5000)) { Fail(name + ": the page did not move by itself"); return; }
            Pump(100);
            TypeKeys("toois");
            string got = text.ToString();
            bool ok = got == "tôi toois";
            if (!ok) failures++;
            Console.WriteLine("{0} \"tooi \", the page moves the focus, \"toois\" -> \"{1}\"{2}", ok ? "ok  " : "FAIL", got,
                ok ? "" : " (expected \"tôi toois\")");

            // v0.4.1: Shift twice changes the last word. After the page moved to its password
            // box, there is no last word to change and nothing may be typed.
            Tap(0x78);
            if (!WaitTitle("vietype-test|t|", 5000)) { Fail(name + ": the page did not move back for the Shift test"); return; }
            Tap(0x1B);
            Pump(50);
            text.Length = 0;
            Tap(0x77); // F8
            TypeKeys("my hair ");
            if (!WaitTitle("vietype-test|p|", 5000)) { Fail(name + ": the page did not move by itself for the Shift test"); return; }
            Pump(400);
            TypeKeys("!");
            Step("\"my hair \", the page moves the focus, Shift twice", "my hair ");
        }
        catch (Exception ex)
        {
            Fail(name + ": " + ex.Message);
        }
        finally
        {
            if (browser != null)
            {
                try
                {
                    // The browser's helper processes go with it.
                    var kill = Process.Start(new ProcessStartInfo("taskkill", "/PID " + browser.Id + " /T /F")
                        { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true });
                    kill.WaitForExit(5000);
                }
                catch (Exception) { }
            }
            Pump(1500);
            try { if (Directory.Exists(profile)) Directory.Delete(profile, true); } catch (Exception) { }
        }
    }

    // Puts the form in front and the keyboard focus in the box. Returns false when Windows refuses.
    static bool TakeFocus(Form f, Control box)
    {
        uint pid;
        uint other = GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        uint me = GetCurrentThreadId();
        if (other != 0 && other != me) AttachThreadInput(me, other, true);
        SetForegroundWindow(f.Handle);
        f.Activate();
        if (other != 0 && other != me) AttachThreadInput(me, other, false);
        box.Focus();
        Pump(300);
        return GetForegroundWindow() == f.Handle && box.Focused;
    }

    static readonly StringBuilder text = new StringBuilder();
    static bool shift;
    // Omnibox mode copies Chrome's address bar: each typed character, except the filler,
    // selects an inline suggestion after the cursor; typing replaces the selection, and a
    // Backspace deletes only the selection when there is one.
    static bool omnibox, selected;
    static void Put(char c) { text.Append(c); selected = omnibox && c != '\u202F'; }
    static int failures;
    static HookProc proc;

    // The key events of the case that runs: what the test sent and what this hook got. A
    // failed case prints them, so a key that Windows lost shows as sent and never got.
    static readonly List<string> events = new List<string>();

    // The counting hook. Windows calls it before the app's hook. firstSeen counts the key
    // events that carry no tag, which are the test's own; the app tags the events it sends.
    static HookProc firstProc;
    static bool counting;
    static int firstSeen, lostKeys;

    static IntPtr OnFirst(int code, IntPtr w, IntPtr l)
    {
        if (code >= 0 && Marshal.ReadIntPtr(l, 16) == IntPtr.Zero) firstSeen++;
        return CallNextHookEx(IntPtr.Zero, code, w, l);
    }

    static IntPtr OnKey(int code, IntPtr w, IntPtr l)
    {
        if (code < 0) return CallNextHookEx(IntPtr.Zero, code, w, l);
        var k = (KBDLLHOOKSTRUCT)Marshal.PtrToStructure(l, typeof(KBDLLHOOKSTRUCT));
        int msg = w.ToInt32();
        bool down = msg == 0x100 || msg == 0x104;
        uint vk = k.vkCode;
        events.Add(string.Format("got  {0:X2}{1} {2} at {3}{4}", vk, vk == 0xE7 ? " U+" + k.scanCode.ToString("X4") : "",
            down ? "down" : "up", k.time, k.dwExtraInfo == IntPtr.Zero ? "" : ", from the app"));
        if (vk == 0x10 || vk == 0xA0 || vk == 0xA1) { shift = down; return CallNextHookEx(IntPtr.Zero, code, w, l); }
        if (vk == 0x11 || vk == 0xA2 || vk == 0xA3) return CallNextHookEx(IntPtr.Zero, code, w, l);
        if (vk == 0x77 || vk == 0x78) return CallNextHookEx(IntPtr.Zero, code, w, l); // F8, F9: orders for the test page
        if (down)
        {
            if (vk == 0xE7) Put((char)k.scanCode);                       // VK_PACKET: a Unicode letter
            else if (vk == 0x08) { if (selected) selected = false; else if (text.Length > 0) text.Length--; } // Backspace
            else if (vk == 0x20) Put(' ');
            else if (vk >= 0x41 && vk <= 0x5A) Put(shift ? (char)vk : char.ToLowerInvariant((char)vk));
            else if (vk >= 0x30 && vk <= 0x39) Put((char)vk);
            else if (vk != 0x1B) text.Append('?');                       // anything unexpected
        }
        return new IntPtr(1);
    }

    static void Pump(int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms) { Application.DoEvents(); Thread.Sleep(2); }
    }

    static void Key(ushort vk, bool up)
    {
        var i = new INPUT { type = 1 };
        i.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u };
        events.Add(string.Format("sent {0:X2} {1} at {2}", vk, up ? "up" : "down", unchecked((uint)Environment.TickCount)));
        int before = firstSeen;
        // A key that Windows does not take makes a case fail with one letter missing, so say so.
        if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1)
            Console.WriteLine("note Windows did not take the test's key 0x{0:X2} ({1})", vk, up ? "up" : "down");
        Pump(15);
        if (counting && firstSeen == before)
        {
            lostKeys++;
            events.Add("lost: Windows gave that key to no hook, so the app did not get it either");
        }
    }

    static void Tap(ushort vk) { Key(vk, false); Key(vk, true); }

    // Letters, digits, space; '<' is Backspace; '^' is a clean Ctrl+Shift press; '!' taps Shift twice;
    // '.' is the period key and '|' is Enter (both show as '?'); '@' is Shift+2 (shows as '2').
    static void TypeKeys(string keys)
    {
        foreach (char c in keys)
        {
            if (c == '<') Tap(0x08);
            else if (c == '\'') Tap(0xDE); // the apostrophe key, shows as '?'
            else if (c == '.') Tap(0xBE);
            else if (c == '|') Tap(0x0D);
            else if (c == '@') { Key(0x10, false); Tap(0x32); Key(0x10, true); }
            else if (c == ' ') Tap(0x20);
            else if (c == '^') { Key(0x11, false); Key(0x10, false); Key(0x10, true); Key(0x11, true); Pump(100); }
            else if (c == '!') { Key(0x10, false); Key(0x10, true); Key(0x10, false); Key(0x10, true); Pump(100); }
            else if (char.IsUpper(c)) { Key(0x10, false); Tap((ushort)c); Key(0x10, true); }
            else Tap((ushort)char.ToUpperInvariant(c));
        }
        Pump(150);
    }

    // Compares what a sequence of several steps typed.
    static void Step(string what, string expected)
    {
        string got = text.ToString();
        bool ok = got == expected;
        if (!ok) failures++;
        Console.WriteLine("{0} {1} -> \"{2}\"{3}", ok ? "ok  " : "FAIL", what, got,
            ok ? "" : " (expected \"" + expected + "\")");
    }

    // The window that must be in front while Case types. This test's hook keeps key events
    // away from the window in front. Since v0.4.6 the app sends its text to Windows 11
    // Notepad as window messages, and no hook holds those back: with Notepad in front, one
    // run typed every case into an open tab. So the cases run in a window of the test, and
    // a case does not run when that window is not in front. The window has no control, and
    // it notes every character that reaches it.
    static Form stage;
    static readonly StringBuilder leaked = new StringBuilder();

    static void Case(string keys, string expected)
    {
        for (int attempt = 0; ; attempt++)
        {
            if (stage != null && GetForegroundWindow() != stage.Handle && !TakeFocus(stage, stage))
            {
                Fail("\"" + keys + "\": the test window is not in front, so the case did not run");
                return;
            }
            Tap(0x1B); // Escape ends the word left over from the last case
            Pump(50);
            text.Length = 0;
            selected = false;
            events.Clear();
            lostKeys = 0;
            TypeKeys(keys);
            // This hook holds every letter back, so a character in the test's window is a
            // key that Windows gave to the window without asking this hook. The capture then
            // misses it, whatever the app did, so the case runs once more.
            bool again = false;
            if (stage != null && leaked.Length > 0)
            {
                Console.WriteLine("note \"{0}\": \"{1}\" reached the test window, so Windows skipped this test's hook for {2} key(s){3}",
                    keys, leaked, leaked.Length, attempt == 0 ? "; the case runs again" : "");
                leaked.Length = 0;
                again = true;
            }
            // The counting hook runs before the app's. A key it missed is a key the app did
            // not get, so the result says nothing about the app.
            if (lostKeys > 0)
            {
                Console.WriteLine("note \"{0}\": Windows gave {1} of the test's key events to no hook{2}",
                    keys, lostKeys, attempt == 0 ? "; the case runs again" : "");
                again = true;
            }
            if (!again || attempt > 0) break;
        }
        string got = text.ToString();
        bool ok = got == expected;
        if (!ok) failures++;
        Console.WriteLine("{0} \"{1}\" -> \"{2}\"{3}", ok ? "ok  " : "FAIL", keys, got,
            ok ? "" : " (expected \"" + expected + "\")");
        if (!ok) foreach (string line in events) Console.WriteLine("     " + line);
    }

    [STAThread]
    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length < 1) { Console.WriteLine("usage: hook-capture-test.exe <vietype.exe> [--now]"); return 2; }
        if (Process.GetProcessesByName("vietype").Length > 0) { Console.WriteLine("Stop vietype first. tests\\live.ps1 stops it and starts it again afterwards."); return 2; }
        if (args.Length < 2 || args[1] != "--now")
        {
            var quiet = Stopwatch.StartNew();
            while (IdleSeconds() < 15)
            {
                if (quiet.Elapsed.TotalMinutes > 10) { Console.WriteLine("The keyboard or mouse was in use for 10 minutes. Not run."); return 2; }
                Thread.Sleep(500);
            }
        }

        proc = OnKey;
        IntPtr hook = SetWindowsHookEx(13, proc, GetModuleHandle(null), 0);
        if (hook == IntPtr.Zero) { Console.WriteLine("hook failed"); return 2; }
        Process v = null;
        IntPtr first = IntPtr.Zero;
        try
        {
            v = Process.Start(args[0]); // its hook installs after ours, so it runs first
            Pump(2000);
            firstProc = OnFirst;
            first = SetWindowsHookEx(13, firstProc, GetModuleHandle(null), 0); // installed last, so it runs before the app's
            counting = first != IntPtr.Zero;
            if (!counting) Console.WriteLine("note the counting hook did not install, so a key that Windows loses fails its case");

            stage = new Form { Text = "vietype test", Width = 320, Height = 100, TopMost = true, ShowInTaskbar = false, KeyPreview = true };
            stage.KeyPress += (sender, e) => { if (e.KeyChar >= ' ') leaked.Append(e.KeyChar); };
            stage.Show();
            Pump(300);
            if (!TakeFocus(stage, stage))
            {
                Console.WriteLine("FAIL Windows did not give the test window the focus. Not run.");
                return 1;
            }

            Case("tieengs vieetj ", "tiếng việt ");
            Case("Vieetj Nam", "Việt Nam");
            Case("nguoiwf ", "người ");
            Case("dduwowngf", "đường");
            Case("hoaf<an", "hoàn");
            Case("ass", "as");
            Case("^tieengs^", "tieengs");
            Case("cuar banj", "của bạn");
            Case("windows ", "windows ");
            Case("tests ", "tests ");
            Case("google ", "google ");
            Case("ko ", "không ");
            Case("Ko ", "Không ");
            Case("dc bn ", "được bạn ");
            Case("dc banj ", "được bạn ");
            Case("khoong ", "không ");
            Case("tie6ng1 ", "tie6ng1 "); // VNI keys stay as typed in Telex mode
            // v0.3: automatic English/Vietnamese detection and the Shift-Shift flip
            Case("anh test thwr tinhs nawng mowis chuwa ", "anh test thử tính năng mới chưa ");
            Case("the best part of Teets ", "the best part of Tết ");
            Case("she cut her hair really short ", "she cut her hair really short ");
            Case("I need to test this now ", "I need to test this now ");
            Case("my hair !", "my hải ");   // the flip changes the last word
            Case("my hair !!", "my hair "); // and back
            Case("tes!t ", "test ");
            // v0.3.2: the screen stays, impossible syllables show the keys at once
            Case("tool", "tool");
            Case("toool ", "tool ");
            Case("tool<i ", "tôi ");
            Case("ddc roi ", "đc roi ");
            Case("class", "class");
            Case("what is ij ", "what is ị "); // v0.3.3: "ij" is not an English word
            // v0.3.4: the whole line decides words that are real in both languages
            Case("I like hats ", "I like hats ");
            Case("we took two taxis ", "we took two taxis ");
            Case("em ddi hats karaoke ", "em đi hát karaoke ");
            Case("em awn its thooi ", "em ăn ít thôi ");
            Case("hats are cool ", "hats are cool ");
            // v0.3.5: a known Vietnamese pair stays together inside an English line
            Case("we should try buns char near the office ", "we should try bún chả near the office ");
            Case("say carm own to her ", "say cảm ơn to her ");
            Case("the buns are hot ", "the buns are hot ");
            // Chrome address bar with inline suggestions (v0.3.1 fix: "tooi" gave "toôi")
            omnibox = true;
            Case("tooi", "tôi");
            Case("tool<i", "tôi");
            Case("tieengs vieetj", "tiếng việt");
            Case("dduwowngf", "đường");
            Case("the best part of Teets ", "the best part of Tết ");
            omnibox = false;
            // v0.3.6: a shortcut fires only for a word of its own
            Case("ddi ko.", "đi không?");
            Case("ko|", "không?");
            Case("Ng@12", "Ng212");
            Case("the.vn|", "the?vn?");
            Case("the. vn ", "the? Việt Nam ");
            // v0.3.6: a word past 64 keys goes through, and the next word works
            Case(new string('x', 70) + " tooi ", new string('x', 70) + " tôi ");

            // v0.3.7: what the user chose stays chosen
            Case("em mix !laij ", "em mix lại "); // since v0.4.0 the space gives "mĩ"; the flip to "mix" survives "lại"
            Case("hiss !", "hiss ");
            Case("toool!", "toool");
            Case("toool<<oi ", "tôi ");
            // v0.3.7: "uơ" at the end of a syllable, contractions, short forms in English
            Case("thuowr xuwa ", "thuở xưa ");
            Case("thuowng em ", "thương em ");
            Case("the best hasn't ", "the best hasn?t ");
            Case("run dd ", "run dd ");
            Case("we should try buns char near ", "we should try bún chả near ");
            // v0.4.0: chat spelling
            Case("em zaayj ", "em zậy ");
            Case("em khoks ", "em khók ");
            Case("gdd ", "gđ ");
            Case("troiwf owiii ddepj quas ", "trời ơiii đẹp quá ");
            Case("em memes ", "em memes ");
            Case("em ddi is ", "em đi is ");
            // Delete the space after a flip or URL, then continue the same word.
            Case("em mix !<a ", "em mixa ");
            Case("as! !<f ", "à ");
            Case("tuoitre.vn <ko ko ", "tuoitre?vnko không ");
            Case("tuoitre. <ko ko ", "tuoitre?ko không ");
            stage.Close();
            stage.Dispose();
            stage = null;

            // v0.3.6: a Win32 password box is left alone
            using (var form = new Form { Text = "vietype test", Width = 320, Height = 180, TopMost = true, ShowInTaskbar = false })
            {
                var normal = new TextBox { Left = 10, Top = 10, Width = 280 };
                var secret = new TextBox { Left = 10, Top = 50, Width = 280, UseSystemPasswordChar = true };
                var second = new TextBox { Left = 10, Top = 90, Width = 280 };
                form.Controls.Add(normal);
                form.Controls.Add(secret);
                form.Controls.Add(second);
                form.Show();
                Pump(300);
                if (!TakeFocus(form, normal))
                {
                    failures++;
                    Console.WriteLine("FAIL password box: Windows did not give the test window the focus, so this part did not run");
                }
                else
                {
                    Case("tooi ", "tôi ");
                    if (TakeFocus(form, secret))
                    {
                        Case("tooi ", "tooi ");
                        Case("toois", "toois");
                        Case("ko ", "ko ");
                        Case("Password123", "Password123");
                    }
                    else { failures++; Console.WriteLine("FAIL password box: no focus"); }
                    if (TakeFocus(form, normal)) Case("tooi ", "tôi ");
                    else { failures++; Console.WriteLine("FAIL normal box after password box: no focus"); }

                    // v0.4.1: the program moves the focus to another box in the middle of a
                    // word, with no key and no click. The half word stays in the first box.
                    Tap(0x1B);
                    Pump(50);
                    text.Length = 0;
                    TypeKeys("tooi");
                    second.Focus();
                    Pump(300);
                    if (!second.Focused) Fail("second box: no focus");
                    else
                    {
                        TypeKeys("s");
                        Step("\"tooi\", the window moves the focus to another box, \"s\"", "tôis");
                    }

                    // v0.4.1: Shift twice after the focus moved into the password box types nothing.
                    if (!TakeFocus(form, normal)) Fail("normal box before the Shift test: no focus");
                    else
                    {
                        Tap(0x1B);
                        Pump(50);
                        text.Length = 0;
                        TypeKeys("my hair ");
                        secret.Focus();
                        Pump(300);
                        if (!secret.Focused) Fail("password box before the Shift test: no focus");
                        else
                        {
                            TypeKeys("!");
                            Step("\"my hair \", the window moves the focus to its password box, Shift twice", "my hair ");
                        }
                        // and in the box where the word was typed, the same keys still change it
                        if (TakeFocus(form, normal)) Case("my hair !", "my hải ");
                    }
                }

                // v0.3.9: the password box of a web page is left alone too. The browsers
                // start while this window has the focus, so Windows lets them come to the front.
                string page = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(args[0])), @"..\tests\password-page.html");
                if (!File.Exists(page)) page = Path.GetFullPath(@"tests\password-page.html");
                if (!File.Exists(page)) Fail("tests\\password-page.html not found, so the browser part did not run");
                else
                {
                    string pf = Environment.GetEnvironmentVariable("ProgramFiles") ?? "";
                    string pf86 = Environment.GetEnvironmentVariable("ProgramFiles(x86)") ?? pf;
                    string edge = Path.Combine(pf86, @"Microsoft\Edge\Application\msedge.exe");
                    if (!File.Exists(edge)) edge = Path.Combine(pf, @"Microsoft\Edge\Application\msedge.exe");
                    string chrome = Path.Combine(pf, @"Google\Chrome\Application\chrome.exe");
                    if (!File.Exists(chrome)) chrome = Path.Combine(pf86, @"Google\Chrome\Application\chrome.exe");
                    BrowserPart("Edge", edge, Path.GetFullPath(page));
                    TakeFocus(form, normal);
                    BrowserPart("Chrome", chrome, Path.GetFullPath(page));
                }
                form.Close();
            }
            v.Refresh();
            Console.WriteLine("vietype at the end of the run: {0:F1} MB private memory, {1} threads",
                v.PrivateMemorySize64 / 1048576.0, v.Threads.Count);
            Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
        }
        finally
        {
            counting = false;
            if (first != IntPtr.Zero) UnhookWindowsHookEx(first);
            UnhookWindowsHookEx(hook);
            if (v != null && !v.HasExited) v.Kill();
        }
        return failures == 0 ? 0 : 1;
    }
}
