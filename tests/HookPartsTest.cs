// Checks parts of the keyboard hook that a typing test cannot reach. It sends no key and
// never takes the focus from the window in front, so it can run while the PC is in use.
// It loads the given vietype.exe, makes a KeyboardHook that is not installed, and calls its
// private methods on small windows of its own. One of them has the class name of Notepad's
// editor, which is how the hook knows a control that takes messages.
//
//   1. ToUnicodeEx gives a letter outside the Western code page (the Greek alpha).
//   2. A control that takes messages is asked for nothing when it gets the focus.
//   3. A key sent as a message leaves no character in the hook's buffer.
//   4. After Ctrl or Alt, a Backspace message waits for the window's answer, and a window
//      that does not answer gets the real key.
//   5. With no window in front, the hook forgets the control that took messages.
//   6. An edit that a window refuses from its first message is reported as not sent.
//   7. An edit of which a window takes the first messages and then goes away is reported
//      as sent, so the key that caused it is not let through on top, and keys go from then
//      on. The window is in this thread, so each message reaches it at once, and it
//      destroys itself after a set count of messages.
//   8. A key with AltGr that types one character goes as that character message: "@" on
//      the German layout and "ą" on the Polish one. A dead key, a key that types nothing, a
//      key that types the same as without AltGr, Ctrl alone and the Windows key stay real
//      keys. Since v0.4.8.
//
// The test loads the Greek keyboard layout for check 1, and the US, German, French and
// Polish layouts for check 8, and unloads each one that was not loaded before. It does not
// make any of them the active layout.
// Usage: hook-parts-test.exe <path to vietype.exe>

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

static class HookPartsTest
{
    delegate IntPtr WndProc(IntPtr h, uint msg, IntPtr w, IntPtr l);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct WNDCLASSEX
    {
        public uint cbSize, style;
        public WndProc lpfnWndProc;
        public int cbClsExtra, cbWndExtra;
        public IntPtr hInstance, hIcon, hCursor, hbrBackground;
        public string lpszMenuName, lpszClassName;
        public IntPtr hIconSm;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct GUITHREADINFO { public int cbSize, flags; public IntPtr active, focus, capture, menuOwner, moveSize, caret; public int l, t, r, b; }

    [StructLayout(LayoutKind.Sequential)]
    struct MSG { public IntPtr hwnd; public uint message; public IntPtr wParam, lParam; public uint time; public int x, y; }

    [StructLayout(LayoutKind.Sequential)]
    struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr dwExtraInfo; }

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern ushort RegisterClassEx(ref WNDCLASSEX c);
    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateWindowEx(uint ex, string cls, string name, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr DefWindowProc(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr SetFocus(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool PeekMessage(out MSG msg, IntPtr hWnd, uint min, uint max, uint remove);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr DispatchMessage(ref MSG msg);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandle(string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr LoadKeyboardLayout(string id, uint flags);
    [DllImport("user32.dll")] static extern bool UnloadKeyboardLayout(IntPtr layout);
    [DllImport("user32.dll")] static extern int GetKeyboardLayoutList(int count, [Out] IntPtr[] list);

    const uint WM_NULL = 0, WM_KEYDOWN = 0x100, WM_KEYUP = 0x101, WM_CHAR = 0x102, EM_GETLIMITTEXT = 0xD5, WM_APP_ERROR = 0x8005;
    const BindingFlags Any = BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;

    static int passed, failed;
    static readonly List<string> got = new List<string>(); // the messages the editor window got
    static int errPosts;
    static IntPtr errLastW, errLastL;
    static WndProc editorProc, plainProc, quitterProc;
    static int quitAfter; // the messages the quitting window takes before it destroys itself
    static object hook;
    static Type hookType;

    static void Check(bool ok, string what)
    {
        if (ok) passed++; else failed++;
        Console.WriteLine("{0} {1}", ok ? "ok  " : "FAIL", what);
    }

    static IntPtr EditorProc(IntPtr h, uint msg, IntPtr w, IntPtr l)
    {
        if (msg == WM_NULL) got.Add("empty");
        else if (msg == WM_CHAR) got.Add("char " + (char)w.ToInt32());
        else if (msg == WM_KEYDOWN) got.Add("down " + w.ToInt32());
        else if (msg == WM_KEYUP) got.Add("up " + w.ToInt32());
        else if (msg == EM_GETLIMITTEXT) { got.Add("limit asked"); return new IntPtr(5); }
        return DefWindowProc(h, msg, w, l);
    }

    static IntPtr PlainProc(IntPtr h, uint msg, IntPtr w, IntPtr l)
    {
        if (msg == WM_APP_ERROR) { errPosts++; errLastW = w; errLastL = l; return IntPtr.Zero; }
        return DefWindowProc(h, msg, w, l);
    }

    static void Drain(IntPtr h)
    {
        MSG m;
        while (PeekMessage(out m, h, 0, 0, 1)) DispatchMessage(ref m);
    }

    static IntPtr QuitterProc(IntPtr h, uint msg, IntPtr w, IntPtr l)
    {
        if (msg == WM_CHAR || msg == WM_KEYDOWN || msg == WM_KEYUP)
        {
            EditorProc(h, msg, w, l);
            if (--quitAfter == 0) DestroyWindow(h);
            return IntPtr.Zero;
        }
        return DefWindowProc(h, msg, w, l);
    }

    static void Register(string name, WndProc proc)
    {
        var c = new WNDCLASSEX();
        c.cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEX));
        c.lpfnWndProc = proc;
        c.hInstance = GetModuleHandle(null);
        c.lpszClassName = name;
        if (RegisterClassEx(ref c) == 0) throw new InvalidOperationException("no window class " + name + ", error " + Marshal.GetLastWin32Error());
    }

    static object Get(string field) { return hookType.GetField(field, Any).GetValue(hook); }
    static void Set(string field, object value) { hookType.GetField(field, Any).SetValue(hook, value); }
    static object Call(string method, params object[] args) { return hookType.GetMethod(method, Any).Invoke(hook, args); }
    static string Seen() { string s = string.Join(", ", got.ToArray()); got.Clear(); return s; }

    // Check 8. Each case: layout, key, scan code, Shift, Ctrl, Alt, Windows key, the message the
    // editor must get ("" for none), whether the key is a dead key, and what the case is.
    static readonly object[][] AltGrCases =
    {
        new object[] { "00000407", 0x51u, 0x10u, false, true, true, false, "char @", false, "AltGr+Q on the German layout" },
        new object[] { "00000415", 0x41u, 0x1Eu, false, true, true, false, "char ą", false, "AltGr+A on the Polish (programmers) layout" },
        new object[] { "0000040C", 0x32u, 0x03u, false, true, true, false, "", true, "AltGr+2 on the French layout, a dead key" },
        new object[] { "00000407", 0x20u, 0x39u, false, true, true, false, "", false, "AltGr+Space on the German layout, which types a plain space" },
        new object[] { "00000409", 0x51u, 0x10u, false, true, true, false, "", false, "Ctrl+Alt+Q on the US layout, which types nothing" },
        new object[] { "00000407", 0x51u, 0x10u, false, true, false, false, "", false, "Ctrl+Q on the German layout" },
        new object[] { "00000407", 0x51u, 0x10u, false, true, true, true, "", false, "AltGr+Q with the Windows key down" },
    };

    static void AltGrChecks(IntPtr editor)
    {
        int count = GetKeyboardLayoutList(0, null);
        var had = new IntPtr[count];
        GetKeyboardLayoutList(count, had);
        var loaded = new List<IntPtr>();
        try
        {
            foreach (object[] c in AltGrCases)
            {
                IntPtr layout = LoadKeyboardLayout((string)c[0], 0x80); // KLF_NOTELLSHELL, not activated
                if (layout == IntPtr.Zero) { Check(false, "Windows did not load layout " + c[0] + ", so \"" + c[9] + "\" did not run"); continue; }
                if (!loaded.Contains(layout)) loaded.Add(layout);
                Set("lastFocus", editor);
                Set("focusByMessage", true);
                Set("deadKey", false);
                Seen();
                bool sent = (bool)Call("PostAltGr", c[1], c[2], c[3], c[4], c[5], c[6], layout);
                string seen = Seen();
                string want = (string)c[7];
                // Caps Lock turns "ą" into "Ą", as the real key would.
                bool right = sent == (want != "") && string.Equals(seen, want, StringComparison.OrdinalIgnoreCase)
                    && (bool)Get("deadKey") == (bool)c[8];
                Check(right && Array.TrueForAll((char[])Get("keyChars"), ch => ch == '\0'),
                    c[9] + ": " + (want == "" ? "goes as the real key" : "goes as \"" + want + "\"")
                    + (seen == "" ? "" : " (the window got: " + seen + ")"));
            }
        }
        finally
        {
            Set("deadKey", false);
            foreach (IntPtr layout in loaded)
                if (Array.IndexOf(had, layout) < 0) UnloadKeyboardLayout(layout);
        }
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length < 1 || !File.Exists(args[0])) { Console.WriteLine("usage: hook-parts-test.exe <path to vietype.exe>"); return 2; }
        Assembly app = Assembly.LoadFrom(Path.GetFullPath(args[0]));
        Console.WriteLine("vietype {0}", app.GetName().Version);
        hookType = app.GetType("Vietype.KeyboardHook", true);
        Type native = app.GetType("Vietype.Native", true);
        IntPtr front = GetForegroundWindow();

        // 1. The Greek layout types "α" with the A key. Until v0.4.6 the declaration of
        // ToUnicodeEx had no character set, and .NET gave back "±".
        int count = GetKeyboardLayoutList(0, null);
        var had = new IntPtr[count];
        GetKeyboardLayoutList(count, had);
        IntPtr greek = LoadKeyboardLayout("00000408", 0x80); // KLF_NOTELLSHELL, not activated
        if (greek == IntPtr.Zero) Check(false, "Windows did not load the Greek layout, so check 1 did not run");
        else
        {
            try
            {
                var buffer = new char[8];
                object n = native.GetMethod("ToUnicodeEx", Any).Invoke(null,
                    new object[] { 0x41u, 0x1Eu, new byte[256], buffer, buffer.Length, 4u, greek });
                Check((int)n == 1 && buffer[0] == 'α',
                    "the A key on the Greek layout: " + n + " character, U+" + ((int)buffer[0]).ToString("X4") + " (right is U+03B1)");
            }
            finally { if (Array.IndexOf(had, greek) < 0) UnloadKeyboardLayout(greek); }
        }

        editorProc = EditorProc;
        plainProc = PlainProc;
        Register("RichEditD2DPT", editorProc);
        Register("VietypePartsTop", plainProc);
        quitterProc = QuitterProc;
        Register("VietypePartsQuitter", quitterProc);
        // A tool window far outside the screen that is never activated.
        IntPtr top = CreateWindowEx(0x08000080, "VietypePartsTop", "", 0x90000000, -32000, -32000, 100, 100,
            IntPtr.Zero, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
        IntPtr editor = CreateWindowEx(0, "RichEditD2DPT", "", 0x50000000, 0, 0, 50, 50, top, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
        if (top == IntPtr.Zero || editor == IntPtr.Zero) { Console.WriteLine("FAIL the test windows were not made"); return 1; }
        hook = Activator.CreateInstance(hookType, true);
        try
        {
            // The focus inside this thread only. The window in front keeps the keyboard.
            SetFocus(editor);
            var info = new GUITHREADINFO();
            info.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
            GetGUIThreadInfo(GetCurrentThreadId(), ref info);
            got.Clear();

            // 2.
            if (info.focus != editor) Check(false, "the test window did not get the focus of its own thread, so check 2 did not run");
            else
            {
                Call("FocusKind", top);
                string seen = Seen();
                Check((bool)Get("focusByMessage") && (IntPtr)Get("lastFocus") == editor, "the hook takes the test window for a control that takes messages");
                Check(seen == "" && (int)Get("focusLimit") == 0, "that control is asked for nothing at focus (it got: " + (seen == "" ? "nothing" : seen) + ")");
            }

            // 3.
            Set("lastFocus", editor);
            Set("focusByMessage", true);
            Set("focusThread", GetCurrentThreadId());
            bool sent = (bool)Call("PostTyped", 0x5Au, 0x2Cu, false); // the Z key
            string typed = Seen();
            var chars = (char[])Get("keyChars");
            bool clean = true;
            foreach (char c in chars) if (c != '\0') clean = false;
            Check(sent && typed.StartsWith("char "), "the Z key goes as one character message (the window got: " + typed + ")");
            Check(clean, "the hook's key buffer holds no character after it");

            // 4.
            Set("modifierSeen", false);
            sent = (bool)Call("PostTyped", 0x08u, 0x0Eu, false);
            Check(sent && Seen() == "down 8, up 8", "Backspace goes as a key message");
            Set("modifierSeen", true);
            Set("modifierAt", Stopwatch.GetTimestamp() - Stopwatch.Frequency); // a second ago
            sent = (bool)Call("PostTyped", 0x08u, 0x0Eu, false);
            Check(sent && Seen() == "empty, down 8, up 8" && !(bool)Get("modifierSeen"),
                "after Ctrl, Backspace waits for the answer to an empty message and then goes");
            Set("modifierSeen", true);
            Set("modifierAt", Stopwatch.GetTimestamp()); // just now: the window gets a moment and is asked twice
            sent = (bool)Call("PostTyped", 0x0Du, 0x1Cu, false);
            Check(sent && Seen() == "empty, empty, down 13, up 13" && !(bool)Get("modifierSeen"),
                "straight after Ctrl, Enter asks twice and then goes");

            // A window of a thread that never reads its messages stands for a Notepad that is behind.
            IntPtr silent = IntPtr.Zero;
            var made = new ManualResetEvent(false);
            var busy = new Thread(() =>
            {
                silent = CreateWindowEx(0x08000080, "VietypePartsTop", "", 0x80000000, -32000, -32000, 10, 10,
                    IntPtr.Zero, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
                made.Set();
                Thread.Sleep(Timeout.Infinite);
            });
            busy.IsBackground = true;
            busy.Start();
            made.WaitOne();
            Set("lastFocus", silent);
            Set("modifierSeen", true);
            Set("modifierAt", Stopwatch.GetTimestamp() - Stopwatch.Frequency);
            Set("waitedOut", false);
            var sw = Stopwatch.StartNew();
            sent = (bool)Call("PostTyped", 0x08u, 0x0Eu, false);
            long waited = sw.ElapsedMilliseconds;
            Check(!sent && (bool)Get("modifierSeen") && (bool)Get("waitedOut") && waited >= 40 && waited < 200,
                "a window that does not answer gets no Backspace message: the real key goes through after " + waited + " ms");
            Type editType = app.GetType("Vietype.Edit", true);
            object edit = Activator.CreateInstance(editType, true);
            editType.GetField("Backspaces").SetValue(edit, 1);
            editType.GetField("Text").SetValue(edit, "â");
            sw.Restart();
            object kept = Call("Deliverable", edit);
            Check(kept == null && sw.ElapsedMilliseconds < 20, "an edit that deletes is dropped for the same key, with no second wait");
            Set("waitedOut", false);
            Set("modifierSeen", false);
            Check(Call("Deliverable", edit) == edit, "with no Ctrl or Alt before it, the edit goes");

            // 5.
            Set("lastFocus", editor);
            Set("focusByMessage", true);
            Set("focusIsEdit", true);
            Set("focusLimit", 5);
            int kind = (int)Call("FocusKind", IntPtr.Zero);
            Check(kind == 0 && (IntPtr)Get("lastFocus") == IntPtr.Zero && !(bool)Get("focusByMessage") && !(bool)Get("focusIsEdit") && (int)Get("focusLimit") == 0,
                "with no window in front, the control of the last window is forgotten");
            Set("lastFocus", editor);
            Set("focusByMessage", true);
            Set("focusLimit", 5);
            IntPtr gone = CreateWindowEx(0x08000080, "VietypePartsTop", "", 0x80000000, -32000, -32000, 10, 10,
                IntPtr.Zero, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
            DestroyWindow(gone);
            kind = (int)Call("FocusKind", gone);
            Check(kind == 0 && (IntPtr)Get("lastFocus") == IntPtr.Zero && !(bool)Get("focusByMessage") && (int)Get("focusLimit") == 0,
                "with a window in front that is gone, the same");

            // 6.
            Set("lastFocus", gone);
            Set("focusByMessage", true);
            sent = (bool)Call("PostEdit", edit);
            Check(!sent && !(bool)Get("focusByMessage"), "an edit that the window refuses from the first message is not sent, and keys go from then on");
            Seen();

            // 7. Two Backspaces and "ôi". The window goes away after the first Backspace,
            // and after the first character.
            editType.GetField("Backspaces").SetValue(edit, 2);
            editType.GetField("Text").SetValue(edit, "ôi");
            foreach (int after in new[] { 1, 5 })
            {
                IntPtr quitter = CreateWindowEx(0, "VietypePartsQuitter", "", 0x50000000, 0, 0, 10, 10, top, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
                quitAfter = after;
                Set("lastFocus", quitter);
                Set("focusByMessage", true);
                Set("modifierSeen", false);
                sent = (bool)Call("PostEdit", edit);
                string seen = Seen();
                Check(sent && !(bool)Get("focusByMessage"),
                    "an edit that the window takes " + after + " message" + (after == 1 ? "" : "s") + " of and then refuses counts as sent, and keys go from then on (the window got: " + seen + ")");
            }

            // 8. AltGr. Since v0.4.8 a character that AltGr types goes as a message.
            AltGrChecks(editor);

            // 9. Errors inside OnMouse and OnKey: caught, reported by posting WM_APP_ERROR once per run.
            object mouseHook = Activator.CreateInstance(hookType, true);
            object savedWatch = hookType.GetField("watch", Any).GetValue(mouseHook);
            try
            {
                errPosts = 0; errLastW = IntPtr.Zero; errLastL = IntPtr.Zero;
                hookType.GetMethod("ReportErrorsTo", Any).Invoke(mouseHook, new object[] { top, WM_APP_ERROR });
                hookType.GetField("watch", Any).SetValue(mouseHook, null); // forces Reset() inside OnMouse to throw
                hookType.GetMethod("OnMouse", Any).Invoke(mouseHook, new object[] { 0, new IntPtr(0x201), IntPtr.Zero });
                Drain(top);
                object firstErr = hookType.GetProperty("HookError", Any).GetValue(mouseHook, null);
                Check(errPosts == 1 && errLastW == IntPtr.Zero && errLastL == new IntPtr(1) && firstErr is NullReferenceException,
                    "first error inside OnMouse keeps the error and posts WM_APP_ERROR once");
                hookType.GetMethod("OnMouse", Any).Invoke(mouseHook, new object[] { 0, new IntPtr(0x201), IntPtr.Zero });
                Drain(top);
                object secondErr = hookType.GetProperty("HookError", Any).GetValue(mouseHook, null);
                Check(errPosts == 1 && object.ReferenceEquals(firstErr, secondErr),
                    "second error inside OnMouse does not post WM_APP_ERROR again");
            }
            finally
            {
                hookType.GetField("watch", Any).SetValue(mouseHook, savedWatch);
                ((IDisposable)mouseHook).Dispose();
            }

            object keyHook = Activator.CreateInstance(hookType, true);
            savedWatch = hookType.GetField("watch", Any).GetValue(keyHook);
            IntPtr kbuf = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(KBDLLHOOKSTRUCT)));
            try
            {
                var ks = new KBDLLHOOKSTRUCT { vkCode = 0x25, scanCode = 0, flags = 0, time = 0, dwExtraInfo = IntPtr.Zero };
                Marshal.StructureToPtr(ks, kbuf, false);
                errPosts = 0; errLastW = IntPtr.Zero; errLastL = IntPtr.Zero;
                hookType.GetMethod("ReportErrorsTo", Any).Invoke(keyHook, new object[] { top, WM_APP_ERROR });
                hookType.GetField("watch", Any).SetValue(keyHook, null);
                hookType.GetField("lastWindow", Any).SetValue(keyHook, new IntPtr(-1)); // forces Handle -> Reset() to throw
                IntPtr ret1 = (IntPtr)hookType.GetMethod("OnKey", Any).Invoke(keyHook, new object[] { 0, new IntPtr(WM_KEYDOWN), kbuf });
                Drain(top);
                object firstErr = hookType.GetProperty("HookError", Any).GetValue(keyHook, null);
                Check(ret1 == IntPtr.Zero && errPosts == 1 && errLastW == IntPtr.Zero && errLastL == new IntPtr(1) && firstErr is NullReferenceException,
                    "first error inside OnKey lets the key through, keeps the error and posts WM_APP_ERROR once");
                hookType.GetMethod("OnKey", Any).Invoke(keyHook, new object[] { 0, new IntPtr(WM_KEYDOWN), kbuf });
                Drain(top);
                object secondErr = hookType.GetProperty("HookError", Any).GetValue(keyHook, null);
                Check(errPosts == 1 && object.ReferenceEquals(firstErr, secondErr),
                    "second error inside OnKey does not post WM_APP_ERROR again");
            }
            finally
            {
                Marshal.FreeHGlobal(kbuf);
                hookType.GetField("watch", Any).SetValue(keyHook, savedWatch);
                ((IDisposable)keyHook).Dispose();
            }
        }
        catch (NullReferenceException)
        {
            Check(false, "this build has no part with a name that the test calls, so the test stopped here");
        }
        finally
        {
            ((IDisposable)hook).Dispose();
            DestroyWindow(top);
        }
        Check(GetForegroundWindow() == front, "the window in front is the same as at the start");
        Console.WriteLine(failed == 0 ? "all passed ({0})" : "{1} failed", passed, failed);
        return failed == 0 ? 0 : 1;
    }
}
