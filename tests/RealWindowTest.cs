// Types into real windows and reads back what each window holds: the title of a test page, the
// value of a browser's address bar through UI Automation, or the text of a box in a window that
// runs as Administrator. tests\HookCaptureTest.cs keeps most keys away from the window in front.
// Most parts here let them through, so they also test what the window does with the edit.
//
// Build it with tests\build-real-window.cmd. Run it with vietype NOT running:
//   real-window-test.exe <vietype.exe> [--now]
// tests\live.ps1 real does that and keeps the saved settings. Every key is sent only while the expected window is in front. If another window
// comes to the front, the part stops.
//
// Parts, chosen with the environment variable VIETYPE_PARTS (comma list, default all but
// "editors"):
//   winforms   three Win32 edit boxes in a window of another process: a normal box, a box that
//              takes 3 characters and a password box. A fourth box has the autocomplete of
//              Windows, the kind Explorer uses
//   notepad    the editor of Windows 11 Notepad, and Notepad's Find box
//   layouts    the same editor with the US-International layout (dead keys) and the Greek
//              layout. It needs "notepad" in the list too, and runs only when named. It
//              changes the keyboard layout of Notepad's window and puts the first one back
//   explorer   the search box of a File Explorer window
//   boxes      a rich text box (RichEdit) and a plain box with several lines, in a second
//              process of this program
//   wpf        the text box and the rich text box of WPF, in a second process of this program
//   qt         a box of the Qt toolkit: the address box of "Open Media" in VLC
//   qtpassword a Qt 6 normal box and password box in PySide6 (tests\real-window\qt-password.py),
//              at 15 ms per key event and with no pause
//   pages      the same three boxes on tests\real-window\page.html in Edge and in Chrome
//   rich       tests\real-window\rich.html in Edge, Chrome and WebView2: a box with several
//              lines and a box that the page edits itself (contenteditable)
//   editors    the public demo pages of eight editor libraries that web programs are built on
//              (Lexical, Slate, ProseMirror, CKEditor 5, TinyMCE, Quill, Draft.js,
//              CodeMirror 6), in WebView2. It needs the internet, so it runs only when named
//   vscode     Visual Studio Code with a throwaway profile, for the programs built on Electron,
//              once with the EditContext input off and once with it on
//   word       a new Word document that is never saved
//   excel      cells of a new Excel workbook that is never saved, one with Excel's own
//              completion of the entry, plus timed key events in edit mode
//   photoshop  the type tool of Adobe Photoshop, in a new document that is never saved. It skips
//              when Photoshop runs already
//   terminal   the prompt of Command Prompt and of PowerShell in Windows Terminal, and of
//              Command Prompt in the classic console window. Enter is never pressed
//   claude     the input line of Claude Code in Windows Terminal, in the empty folder
//              %TEMP%\vietype-claude-part, which the first run trusts. Enter never goes to the prompt
//   webview    the same page in a WebView2 control inside a WinForms window
//   firefox    the same page in Firefox, and rich.html
//   coccoc     the same page and the address bar in Cốc Cốc
//   keepass    KeePass's own typing code types a user name, Tab and a password into the page
//   elevated   a window that runs as Administrator gets keys while vietype runs as a normal user
//   addressbar Chrome and Edge address bars, with history that matches what is typed
//   credui     the Windows Security prompt (CredUIPromptForWindowsCredentials). It runs above
//              medium integrity, so the part checks that level and vietype's note instead of
//              typing. It runs last, because it starts vietype again
//
// webview, editors, firefox, coccoc, keepass and qtpassword need programs that are not in the
// repository.
// tests\real-window\README.md says where each one goes. A part whose program is missing prints
// "skip" and the other parts run. A line that starts with "limit" is a result the README lists
// under "Known limits": it is printed and does not count as a failure.
//
// The parts from notepad to terminal, and firefox, type each line three ways: with 15 ms after each key
// event, with no pause, and while the program in front is stopped (NtSuspendProcess), so that
// the whole line waits in its queue. The third way is how a slow or busy PC looks to the app.
// Explorer is the one program the test does not stop, because it is also the taskbar.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Automation;
using System.Windows.Forms;
using Microsoft.Win32;

static class RealWindowTest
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
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize, dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);

    sealed class Lost : Exception { public Lost(string m) : base(m) { } }

    static readonly StringBuilder text = new StringBuilder();
    static bool shift;
    static bool swallow = true; // true: keep letters away from the window in front and rebuild the text here
    static int seen;            // key-down events this hook got while it let keys through
    static string guard;        // while keys go through, the window in front must carry this in its title
    static int failures;
    static HookProc proc;
    static Process v;
    static string vietypeExe, kit, dl;

    static double IdleSeconds()
    {
        var info = new LASTINPUTINFO { cbSize = 8 };
        GetLastInputInfo(ref info);
        return unchecked((uint)Environment.TickCount - info.dwTime) / 1000.0;
    }

    static string FrontTitle()
    {
        var s = new StringBuilder(1024);
        GetWindowText(GetForegroundWindow(), s, s.Capacity);
        return s.ToString();
    }

    static string FrontClass()
    {
        var s = new StringBuilder(256);
        GetClassName(GetForegroundWindow(), s, s.Capacity);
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

    static void Report(string what, string got, string expected)
    {
        bool ok = got == expected;
        if (!ok) failures++;
        Console.WriteLine("{0} {1} -> \"{2}\"{3}", ok ? "ok  " : "FAIL", what, got,
            ok ? "" : " (expected \"" + expected + "\")");
    }

    static IntPtr OnKey(int code, IntPtr w, IntPtr l)
    {
        if (code < 0) return CallNextHookEx(IntPtr.Zero, code, w, l);
        var k = (KBDLLHOOKSTRUCT)Marshal.PtrToStructure(l, typeof(KBDLLHOOKSTRUCT));
        int msg = w.ToInt32();
        bool down = msg == 0x100 || msg == 0x104;
        uint vk = k.vkCode;
        if (!swallow)
        {
            if (down) seen++;
            return CallNextHookEx(IntPtr.Zero, code, w, l);
        }
        if (vk == 0x10 || vk == 0xA0 || vk == 0xA1) { shift = down; return CallNextHookEx(IntPtr.Zero, code, w, l); }
        if (vk == 0x11 || vk == 0xA2 || vk == 0xA3) return CallNextHookEx(IntPtr.Zero, code, w, l);
        if (vk == 0x71 || vk == 0x73 || vk == 0x77 || vk == 0x78) return CallNextHookEx(IntPtr.Zero, code, w, l); // F2, F4, F8, F9: orders for the test page
        if (down)
        {
            if (vk == 0xE7) text.Append((char)k.scanCode);               // VK_PACKET: a Unicode letter
            else if (vk == 0x08) { if (text.Length > 0) text.Length--; } // Backspace
            else if (vk == 0x20) text.Append(' ');
            else if (vk >= 0x41 && vk <= 0x5A) text.Append(shift ? (char)vk : char.ToLowerInvariant((char)vk));
            else if (vk >= 0x30 && vk <= 0x39) text.Append((char)vk);
            else if (vk != 0x1B) text.Append('?');
        }
        return new IntPtr(1);
    }

    static void Pump(int ms)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms) { Application.DoEvents(); Thread.Sleep(2); }
    }

    static void RawKey(ushort vk, ushort scan, uint flags)
    {
        var i = new INPUT { type = 1 };
        i.u.ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = flags };
        SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT)));
        if (keyPause > 0) Pump(keyPause);
    }

    // The pause after each key event. With 0 the keys come faster than a window can take
    // them, which is how a slow PC looks to the app at normal typing speed.
    static int keyPause = 15;
    const string FastKeys = "banj owi, banj test giufm minhf file duowis ddaay xem cos caanf fix gif khoong. Do you want to eat buns char ";
    const string FastText = "bạn ơi, bạn test giùm mình file dưới đây xem có cần fix gì không. Do you want to eat bún chả ";

    static void ReleaseModifiers()
    {
        RawKey(0x10, 0, 2);
        RawKey(0x11, 0, 2);
        RawKey(0x12, 0, 2);
    }

    static void CheckGuard()
    {
        if (guard == null) return;
        string title = FrontTitle();
        if (title.IndexOf(guard, StringComparison.Ordinal) >= 0) return;
        ReleaseModifiers();
        throw new Lost("another window came to the front (\"" + title + "\"), so the typing stopped" +
            (typing != null ? " before key " + (typingAt + 1) + " of \"" + typing + "\"" : ""));
    }

    static void Key(ushort vk, bool up)
    {
        if (!up) CheckGuard();
        RawKey(vk, 0, up ? 2u : 0u);
    }

    static void Tap(ushort vk) { Key(vk, false); Key(vk, true); }

    // A character the keyboard has no key for, sent the way an on-screen keyboard sends it.
    static void Uni(char c)
    {
        CheckGuard();
        RawKey(0, c, 4);
        RawKey(0, c, 4 | 2);
    }

    // Letters, digits, space; '<' is Backspace; '!' taps Shift twice; '|' is Enter; a tab is
    // Tab; '.', ',', ':', '/', '-' and the apostrophe are their keys; '{' presses Shift and
    // '}' lets it go; '^' taps Ctrl; anything outside ASCII goes as a Unicode character.
    static void TypeKeys(string keys)
    {
        if (keyPause < 0) TypeStopped(keys);
        else TypeNow(keys);
    }

    [DllImport("ntdll.dll")] static extern int NtSuspendProcess(IntPtr process);
    [DllImport("ntdll.dll")] static extern int NtResumeProcess(IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32FirstW(IntPtr snap, ref PROCESSENTRY32 e);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32NextW(IntPtr snap, ref PROCESSENTRY32 e);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct PROCESSENTRY32
    {
        public uint dwSize, cntUsage, th32ProcessID; public IntPtr th32DefaultHeapID;
        public uint th32ModuleID, cntThreads, th32ParentProcessID; public int pcPriClassBase; public uint dwFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string szExeFile;
    }

    // With a pause of Stopped, the program in front does not run while the keys are typed:
    // the whole line waits in its queue, and then the program takes it in one go. That is
    // the far end of "the program is behind", which a slow or busy PC reaches at normal
    // typing speed. stopTree also stops the processes that the program started, which is
    // where a browser or an Electron program does its editing.
    const int Stopped = -1;
    static bool stopTree;

    // The process of the window in front and, with tree, every process it started.
    static List<Process> Family(bool tree)
    {
        uint pid;
        GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        var ids = new List<uint> { pid };
        if (tree)
        {
            var parent = new Dictionary<uint, uint>();
            IntPtr snap = CreateToolhelp32Snapshot(2, 0); // TH32CS_SNAPPROCESS
            var e = new PROCESSENTRY32();
            e.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32));
            if (Process32FirstW(snap, ref e))
                do { parent[e.th32ProcessID] = e.th32ParentProcessID; } while (Process32NextW(snap, ref e));
            CloseHandle(snap);
            for (int i = 0; i < ids.Count; i++)
                foreach (var kv in parent)
                    if (kv.Value == ids[i] && kv.Key != 0 && !ids.Contains(kv.Key)) ids.Add(kv.Key);
        }
        var all = new List<Process>();
        DateTime first = DateTime.MinValue;
        foreach (uint id in ids)
        {
            try
            {
                Process q = Process.GetProcessById((int)id);
                // A process id can be used again. A process that started before the program
                // in front is not one that the program started.
                if (all.Count == 0) first = q.StartTime;
                else if (q.StartTime < first) continue;
                all.Add(q);
            }
            catch (Exception) { }
        }
        return all;
    }

    static void TypeStopped(string keys)
    {
        var held = new List<Process>();
        try
        {
            foreach (Process q in Family(stopTree))
            {
                try { if (NtSuspendProcess(q.Handle) == 0) held.Add(q); }
                catch (Exception) { }
            }
            keyPause = 4;
            TypeNow(keys);
        }
        finally
        {
            keyPause = Stopped;
            for (int i = held.Count - 1; i >= 0; i--)
            {
                try { NtResumeProcess(held[i].Handle); }
                catch (Exception) { }
            }
        }
        if (held.Count == 0) throw new Lost("the program in front could not be stopped");
    }

    // AltGr and a key, the way a keyboard sends it: the right Alt key with its scan code.
    // On a layout with AltGr, Windows adds the left Ctrl itself. A left Ctrl sent by the test
    // as well made Notepad open a new tab at the next Space, also with no app running.
    static void AltGr(ushort vk)
    {
        CheckGuard();
        RawKey(0xA5, 0x38, 1);
        Tap(vk);
        RawKey(0xA5, 0x38, 1 | 2);
    }

    static string typing; // the line being typed and the place in it, for the message when the typing stops
    static int typingAt;

    static void TypeNow(string keys)
    {
        typing = keys;
        for (int i = 0; i < keys.Length; i++)
        {
            typingAt = i;
            char c = keys[i];
            // "[DD]" taps the key with that virtual-key code; "@q" is AltGr with the Q key.
            // Only the layout cases use them.
            if (c == '[') { int end = keys.IndexOf(']', i); Tap(Convert.ToUInt16(keys.Substring(i + 1, end - i - 1), 16)); i = end; }
            else if (c == '@') { i++; AltGr((ushort)char.ToUpperInvariant(keys[i])); }
            else if (c == '<') Tap(0x08);
            else if (c == '.') Tap(0xBE);
            else if (c == ',') Tap(0xBC);
            else if (c == '|') Tap(0x0D);
            else if (c == '\t') Tap(0x09);
            else if (c == '/') Tap(0xBF);
            else if (c == '-') Tap(0xBD);
            else if (c == '\'') Tap(0xDE);
            else if (c == '{') Key(0x10, false);
            else if (c == '}') Key(0x10, true);
            else if (c == '^') Tap(0x11);
            else if (c == ':') { Key(0x10, false); Tap(0xBA); Key(0x10, true); }
            else if (c == ' ') Tap(0x20);
            else if (c == '!') { Key(0x10, false); Key(0x10, true); Key(0x10, false); Key(0x10, true); Pump(100); }
            else if (c > 127) Uni(c);
            else if (char.IsUpper(c)) { Key(0x10, false); Tap((ushort)c); Key(0x10, true); }
            else Tap((ushort)char.ToUpperInvariant(c));
        }
        typing = null;
        Pump(150);
    }

    // Types with the letters kept away from the window in front, as tests\HookCaptureTest.cs does.
    static void Case(string keys, string expected)
    {
        Tap(0x1B);
        Pump(50);
        text.Length = 0;
        TypeKeys(keys);
        Report("\"" + keys + "\"", text.ToString(), expected);
    }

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

    static Stopwatch sinceStart;

    static void StartV()
    {
        v = Process.Start(vietypeExe); // its hook installs after ours, so Windows calls it first
        sinceStart = Stopwatch.StartNew();
        Pump(2000);
    }

    static void StopV()
    {
        if (v != null && !v.HasExited) { v.Kill(); v.WaitForExit(3000); }
        v = null;
        Pump(300);
    }

    static void KillTree(Process p)
    {
        if (p == null) return;
        try
        {
            var kill = Process.Start(new ProcessStartInfo("taskkill", "/PID " + p.Id + " /T /F")
                { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true });
            kill.WaitForExit(5000);
        }
        catch (Exception) { }
    }

    // Stops every process whose program file is inside a folder. Firefox starts itself again
    // under a new process id, so the id the test got is not enough.
    static void KillByFolder(string name, string folder)
    {
        foreach (Process p in Process.GetProcessesByName(name))
        {
            try
            {
                if (p.MainModule.FileName.StartsWith(folder, StringComparison.OrdinalIgnoreCase)) p.Kill();
            }
            catch (Exception) { }
        }
    }

    static void DeleteFolder(string dir)
    {
        for (int i = 0; i < 5; i++)
        {
            try { if (Directory.Exists(dir)) Directory.Delete(dir, true); return; }
            catch (Exception) { Pump(700); }
        }
    }

    // ---- the test page: fields in the window title ----

    // 2 is the normal box, 3 the box that takes 3 characters, 4 the password box.
    static string Field(int i)
    {
        string[] p = FrontTitle().Split('|');
        return i < p.Length ? p[i].Replace('_', ' ') : "(no title)";
    }

    // Empties the box with the focus, types into it for real and reads it back from the title.
    static void Real(string what, int field, string keys, string expected)
    {
        Tap(0x1B);
        Pump(40);
        Tap(0x71); // F2
        Pump(250);
        TypeKeys(keys);
        Pump(350);
        Report(what + " \"" + keys + "\"", Field(field), expected);
    }

    // A case with a known limit. "limit" is what the app is known to give there; it is
    // printed and not counted as a failure. Anything else but the right text is a failure.
    static void Limit(string what, int field, string keys, string right, string limit)
    {
        Tap(0x1B);
        Pump(40);
        Tap(0x71); // F2
        Pump(250);
        TypeKeys(keys);
        Pump(350);
        string got = Field(field);
        if (got == limit && limit != right)
            Console.WriteLine("limit {0} \"{1}\" -> \"{2}\" (right would be \"{3}\")", what, keys, got, right);
        else Report(what + " \"" + keys + "\"", got, right);
    }

    static bool NextBox(string name, string where)
    {
        Tap(0x1B);
        Tap(0x78); // F9
        if (!WaitTitle("vietype-test|" + where + "|", 5000)) { Fail(name + ": the page did not move to box " + where); return false; }
        Pump(400);
        return true;
    }

    static void PagePart(string name, Func<Process> start, Action after)
    {
        PagePart(name, start, after, false);
    }

    static void PagePart(string name, Func<Process> start, Action after, bool autocomplete)
    {
        Process browser = null;
        try
        {
            browser = start();
            if (browser == null) return;
            if (!WaitTitle("vietype-test|t|", 40000))
            {
                Fail(name + ": the test page did not come to the front (in front: \"" + FrontTitle() + "\"), so this part did not run");
                return;
            }
            Pump(800);
            Console.WriteLine("-- {0}: window class {1}", name, FrontClass());
            swallow = false;
            guard = "vietype-test|";

            bool chromium = name == "Chrome" || name == "Edge";
            if (chromium)
            {
                // Type into the capped box before any other field can start
                // the browser's accessibility provider.
                if (!NextBox(name, "m")) return;
                Real(name + " first field", 3, "toois", "tối");
                Tap(0x73); // F4 clears the page and returns to its first field.
                if (!WaitTitle("vietype-test|t|", 5000)) { Fail(name + ": could not return to the first field"); return; }
            }
            Console.WriteLine("-- {0}: normal box, read back from the page", name);
            Real(name, 2, "tieengs vieetj ", "tiếng việt ");
            Real(name, 2, "dduwowngf", "đường");
            Real(name, 2, "em zaayj ", "em zậy ");
            Real(name, 2, "I need to test this now ", "I need to test this now ");
            // The same kind of line with no pause between the keys.
            keyPause = 0;
            try { Real(name + ", no pause between keys,", 2, FastKeys, FastText); }
            finally { keyPause = 15; }

            if (!NextBox(name, "m")) return;
            Real(name, 3, "abcdef", "abc");
            if (autocomplete || chromium)
            {
                // Win32 and Chromium expose the length and limit. A mark key can
                // still change a full word. A dropped letter must end the word.
                Console.WriteLine("-- {0}: box that takes 3 characters", name);
                Real(name, 3, "toois", "tối");
                Real(name, 3, "vieetj", "viê");
                Real(name, 3, "nguoiwf", "ngu");
                Real(name, 3, "bes ", "bé ");
                Real(name, 3, "best ", "bes");
                Real(name, 3, "too!", "too");
                // The box drops what an edit puts past its limit. The word ends there.
                Real(name, 3, "tool<", "to");
                Real(name, 3, "toois!!", "too");
                Real(name, 3, "tooi !", "tôi");
                if (chromium)
                {
                    keyPause = 0;
                    try
                    {
                        Real(name + " no pause", 3, "toois", "tối");
                        Real(name + " no pause", 3, "vieetj", "viê");
                        Real(name + " no pause", 3, "nguoiwf", "ngu");
                    }
                    finally { keyPause = 15; }
                }
            }
            else
            {
                // Other browser hosts may not expose maxlength.
                Console.WriteLine("-- {0}: box with maxlength=3", name);
                Limit(name, 3, "toois", "tối", "ối");
                Limit(name, 3, "vieetj", "viê", "ệt");
                Limit(name, 3, "nguoiwf", "ngu", "ời");
            }
            Real(name, 3, "ddi", "đi");
            Real(name, 3, "tas", "tá");

            if (!NextBox(name, "p")) return;
            Console.WriteLine("-- {0}: password box, read back from the page", name);
            Real(name, 4, "tooi ", "tooi ");
            Real(name, 4, "Password123", "Password123");
            Real(name, 4, "aa<aw", "aaw");

            if (!NextBox(name, "t")) return;
            Console.WriteLine("-- {0}: normal box again", name);
            Real(name, 2, "tooi ", "tôi ");

            if (autocomplete)
            {
                Tap(0x1B);
                Tap(0x77); // F8
                if (!WaitTitle("vietype-test|a|", 5000)) { Fail(name + ": the window did not move to its autocomplete box"); return; }
                Pump(400);
                Console.WriteLine("-- {0}: box with autocomplete. The window reports the text without the selected suggestion", name);
                Real(name, 5, "tooi", "tôi");
                Real(name, 5, "toois", "tối");
                Real(name, 5, "tool<i", "tôi");
                Real(name, 5, "dduwowngf", "đường");
                Real(name, 5, "the best ", "the best ");
            }
        }
        catch (Lost ex) { Fail(name + ": " + ex.Message); }
        catch (Exception ex) { Fail(name + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            guard = null;
            swallow = true;
            ReleaseModifiers();
            KillTree(browser);
            if (after != null) after();
            Pump(1500);
        }
    }

    static string Chromium(string which)
    {
        if (which == "CocCoc")
        {
            // A copy unpacked from the offline installer, never installed.
            string unpacked = Path.Combine(dl, @"coccoc\app\Browser-bin\browser.exe");
            return File.Exists(unpacked) ? unpacked : null;
        }
        string pf = Environment.GetEnvironmentVariable("ProgramFiles") ?? "";
        string pf86 = Environment.GetEnvironmentVariable("ProgramFiles(x86)") ?? pf;
        string rel = which == "Edge" ? @"Microsoft\Edge\Application\msedge.exe" : @"Google\Chrome\Application\chrome.exe";
        string a = Path.Combine(pf, rel), b = Path.Combine(pf86, rel);
        return File.Exists(a) ? a : File.Exists(b) ? b : null;
    }

    // "MAP * 127.0.0.1" sends every name to this PC, so a throwaway browser reaches nothing outside.
    const string ChromiumFlags = "--no-first-run --no-default-browser-check --disable-sync --host-resolver-rules=\"MAP * 127.0.0.1\" ";

    static Process StartChromiumApp(string which, string profile, string url)
    {
        string exe = Chromium(which);
        if (exe == null) { Console.WriteLine("skip {0}: not installed", which); return null; }
        return Process.Start(new ProcessStartInfo(exe,
            "--user-data-dir=\"" + profile + "\" " + ChromiumFlags + "--window-size=600,520 --app=" + url) { UseShellExecute = false });
    }

    // ---- Win32 edit boxes in a window of another process ----

    // Runs in a second copy of this program. The window title carries the state, in the same
    // form as the test page: which box has the focus and what each one holds.
    static int EditBox()
    {
        var form = new Form { Text = "vietype-test|loading", Width = 420, Height = 240, TopMost = true, KeyPreview = true };
        var t = new TextBox { Left = 10, Top = 10, Width = 380 };
        var m = new TextBox { Left = 10, Top = 50, Width = 380, MaxLength = 3 };
        var p = new TextBox { Left = 10, Top = 90, Width = 380, UseSystemPasswordChar = true };
        var a = new TextBox { Left = 10, Top = 130, Width = 380, AutoCompleteMode = AutoCompleteMode.Append, AutoCompleteSource = AutoCompleteSource.CustomSource };
        a.AutoCompleteCustomSource.AddRange(new[] { "tool.example", "tooi.example", "tôi.example", "tối.example", "the.example", "dduwowngf.example", "đường.example", "đu.example" });
        var boxes = new[] { t, m, p };
        foreach (TextBox b in new[] { t, m, p, a }) form.Controls.Add(b);
        Func<string, string> u = s => s.Replace(' ', '_');
        var timer = new System.Windows.Forms.Timer { Interval = 30 };
        timer.Tick += (s, e) =>
        {
            string where = t.Focused ? "t" : m.Focused ? "m" : p.Focused ? "p" : a.Focused ? "a" : "-";
            // The suggestion that autocomplete adds is selected up to the end of the text.
            string typed = a.SelectionLength > 0 && a.SelectionStart + a.SelectionLength == a.Text.Length
                ? a.Text.Substring(0, a.SelectionStart) : a.Text;
            string title = "vietype-test|" + where + "|" + u(t.Text) + "|" + u(m.Text) + "|" + u(p.Text) + "|" + u(typed) + "|";
            if (form.Text != title) form.Text = title;
        };
        form.KeyDown += (s, e) =>
        {
            TextBox now = t.Focused ? t : m.Focused ? m : p.Focused ? p : a.Focused ? a : null;
            if (e.KeyCode == Keys.F9) boxes[(Array.IndexOf(boxes, now) + 1) % boxes.Length].Focus();
            else if (e.KeyCode == Keys.F8) a.Focus();
            else if (e.KeyCode == Keys.F2) { if (now != null) now.Text = ""; }
            else if (e.KeyCode == Keys.F4 && !e.Alt) { foreach (TextBox b in new[] { t, m, p, a }) b.Text = ""; t.Focus(); }
            else return;
            e.Handled = true;
            e.SuppressKeyPress = true;
        };
        form.Shown += (s, e) => { TakeFocus(form, t); timer.Start(); };
        Application.Run(form);
        return 0;
    }

    // ---- KeePass ----

    static void KeePassPart(string pageUrl)
    {
        string kp = Path.Combine(dl, @"keepass\app\kptype.exe");
        if (!File.Exists(kp)) { Console.WriteLine("skip KeePass: {0} not built", kp); return; }
        string profile = Path.Combine(Path.GetTempPath(), "vietype-real-keepass");
        Process browser = null;
        try
        {
            browser = StartChromiumApp("Chrome", profile, pageUrl + "?nomax");
            if (browser == null) return;
            if (!WaitTitle("vietype-test|t|", 40000)) { Fail("KeePass: the test page did not come to the front"); return; }
            Pump(800);
            swallow = false;
            guard = "vietype-test|";
            Console.WriteLine("-- KeePass {0} types a user name, Tab and a password into the page in Chrome",
                FileVersionInfo.GetVersionInfo(Path.Combine(Path.GetDirectoryName(kp), "KeePass.exe")).FileVersion);
            // KeePass sends plain letter keys, which the app cannot tell from typed ones. The
            // third text is what the user-name box is known to hold when the name has the shape
            // of a Vietnamese word. The password box must always hold the password as sent.
            string[][] logins =
            {
                new[] { "admin", "Password123", null },
                new[] { "tooi", "tooiddaay", "tôi" },
                new[] { "nguyenxuan", "Paassword12", null },
                new[] { "hoas", "aaeeoodd1", "hóa" },
                new[] { "anhtuan", "matkhaucuatoois", null },
                new[] { "thuw.nguyen", "dduwowngf2026", "thư.nguyen" },
            };
            foreach (string[] login in logins)
            {
                Tap(0x1B);
                Tap(0x73); // F4: empty both boxes, focus the normal box
                if (!WaitTitle("vietype-test|t|||", 3000)) { Fail("KeePass: the page did not empty its boxes"); return; }
                Pump(500);
                CheckGuard();
                var p = Process.Start(new ProcessStartInfo(kp, "\"" + login[0] + "{TAB}" + login[1] + "\"")
                    { UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true });
                var sw = Stopwatch.StartNew();
                while (!p.HasExited && sw.ElapsedMilliseconds < 20000) Pump(20);
                if (!p.HasExited) { p.Kill(); Fail("KeePass: its typing did not end"); return; }
                string err = p.StandardError.ReadToEnd().Trim();
                if (p.ExitCode != 0) { Fail("KeePass: " + err); return; }
                Pump(700);
                string what = "KeePass types \"" + login[0] + "\", Tab, \"" + login[1] + "\"";
                string name = Field(2);
                Report(what + ": the password box holds", Field(4), login[1]);
                if (login[2] != null && name == login[2])
                    Console.WriteLine("limit {0}: the user-name box holds \"{1}\" (right would be \"{2}\")", what, name, login[0]);
                else Report(what + ": the user-name box holds", name, login[0]);
            }
        }
        catch (Lost ex) { Fail("KeePass: " + ex.Message); }
        catch (Exception ex) { Fail("KeePass: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            guard = null;
            swallow = true;
            ReleaseModifiers();
            KillTree(browser);
            Pump(1500);
            DeleteFolder(profile);
        }
    }

    // ---- a window that runs as Administrator ----

    // Runs in a copy of this program started as Administrator. It shows a box, types into it
    // and writes what the box holds to a file.
    static int AdminBox(string resultFile, string keys)
    {
        var lines = new List<string>();
        try
        {
            bool elevated = new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
            lines.Add("elevated=" + elevated);
            using (var form = new Form { Text = "vietype admin test", Width = 380, Height = 120, TopMost = true })
            {
                var box = new TextBox { Left = 10, Top = 10, Width = 340 };
                form.Controls.Add(box);
                form.Show();
                Pump(500);
                bool focus = TakeFocus(form, box);
                lines.Add("focus=" + focus);
                if (focus && keys == TrayClick)
                {
                    // A click on vietype's icon: the taskbar comes to the front, and the icon
                    // gets the click. This window runs as Administrator, so it may send both.
                    Pump(1500);
                    IntPtr taskbar = FindWindow("Shell_TrayWnd", null);
                    IntPtr icon = FindWindow("VietypeTrayMessageWindow", null);
                    SetForegroundWindow(taskbar);
                    Pump(300);
                    lines.Add("taskbar=" + (GetForegroundWindow() == taskbar));
                    lines.Add("click=" + (icon != IntPtr.Zero && PostMessage(icon, 0x8001, IntPtr.Zero, new IntPtr(0x0202)))); // WM_LBUTTONUP
                    Pump(3500);
                    lines.Add("text=" + box.Text);
                }
                else if (focus)
                {
                    guard = "vietype admin test";
                    TypeKeys(keys);
                    Pump(800);
                    lines.Add("text=" + box.Text);
                }
                form.Close();
            }
        }
        catch (Exception ex) { lines.Add("error=" + ex.Message); }
        File.WriteAllLines(resultFile, lines.ToArray(), new UTF8Encoding(false));
        return 0;
    }

    const string SettingsKey = @"HKEY_CURRENT_USER\Software\vietype";
    const string AdminKeys = "tieengs vieetj ddi ko ";
    const string TrayClick = "--tray-click";
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string title);

    // Saves a picture of the bottom-right corner of the main screen, where Windows shows a
    // notification. A program cannot read a notification of another program on Windows 11,
    // so a person looks at the picture. Without VIETYPE_PICTURES no picture is made.
    static string CornerPicture(string name)
    {
        string dir = Environment.GetEnvironmentVariable("VIETYPE_PICTURES");
        if (string.IsNullOrEmpty(dir)) return null;
        try
        {
            Directory.CreateDirectory(dir);
            System.Drawing.Rectangle screen = Screen.PrimaryScreen.Bounds;
            const int w = 560, h = 320;
            string path = Path.Combine(dir, name);
            using (var bmp = new System.Drawing.Bitmap(w, h))
            {
                using (System.Drawing.Graphics g = System.Drawing.Graphics.FromImage(bmp))
                    g.CopyFromScreen(screen.Right - w, screen.Bottom - h, 0, 0, bmp.Size);
                bmp.Save(path, System.Drawing.Imaging.ImageFormat.Png);
            }
            return path;
        }
        catch (Exception) { return null; }
    }

    // Starts the window that runs as Administrator and waits until it has typed and closed.
    // Returns the text its box held, or null after a failure, which it reports.
    static string AdminRun(string result, string pictureName, out int sawKeys, out string picture)
    {
        return AdminRun(result, pictureName, AdminKeys, 2000, out sawKeys, out picture);
    }

    static string AdminRun(string result, string pictureName, string keys, int pictureMs, out int sawKeys, out string picture)
    {
        sawKeys = 0;
        picture = null;
        if (File.Exists(result)) File.Delete(result);
        string self = Process.GetCurrentProcess().MainModule.FileName;
        swallow = false; // this hook only counts what it is given
        seen = 0;
        Process p;
        try
        {
            p = Process.Start(new ProcessStartInfo(self, "--admin-box \"" + result + "\" \"" + keys + "\"")
                { UseShellExecute = true, Verb = "runas" });
        }
        catch (Exception ex) { swallow = true; Fail("Administrator window: Windows did not start it: " + ex.Message); return null; }
        var sw = Stopwatch.StartNew();
        bool taken = false;
        while (!p.HasExited && sw.ElapsedMilliseconds < 30000)
        {
            Pump(20);
            if (!taken && sw.ElapsedMilliseconds >= pictureMs) { taken = true; picture = CornerPicture(pictureName); }
        }
        sawKeys = seen;
        swallow = true;
        if (!p.HasExited) { Fail("Administrator window: it did not close"); return null; }
        if (!File.Exists(result)) { Fail("Administrator window: no result file"); return null; }
        var got = new Dictionary<string, string>();
        foreach (string line in File.ReadAllLines(result, Encoding.UTF8))
        {
            int eq = line.IndexOf('=');
            if (eq > 0) got[line.Substring(0, eq)] = line.Substring(eq + 1);
        }
        string val;
        if (got.TryGetValue("taskbar", out val)) Console.WriteLine("     the taskbar came to the front: {0}", val);
        if (got.TryGetValue("click", out val) && val != "True") { Fail("Administrator window: the click on the icon was not sent"); return null; }
        Console.WriteLine("     the window ran as Administrator: {0}; it had the focus: {1}",
            got.TryGetValue("elevated", out val) ? val : "?", got.TryGetValue("focus", out val) ? val : "?");
        if (got.TryGetValue("error", out val)) { Fail("Administrator window: " + val); return null; }
        if (!got.TryGetValue("text", out val)) { Fail("Administrator window: it typed nothing"); return null; }
        return val;
    }

    static string Note()
    {
        object v = Registry.GetValue(SettingsKey, "AdminNotice", null);
        return v is int && (int)v == 1 ? "there" : "absent";
    }

    static string VietnameseOn()
    {
        object v = Registry.GetValue(SettingsKey, "Enabled", null);
        return v is int ? ((int)v == 1 ? "on" : "off") : "not set";
    }

    static void ElevatedPart(Form anchor, Control box)
    {
        string result = Path.Combine(Path.GetTempPath(), "vietype-real-admin.txt");
        try
        {
            Console.WriteLine("-- a window that runs as Administrator, with vietype as a normal user");
            string before = Note();
            // On new settings vietype shows "vietype đang chạy" when it starts. Windows shows one
            // notification at a time, so the picture waits until that one has gone.
            while (sinceStart != null && sinceStart.ElapsedMilliseconds < 12000) Pump(100);
            TakeFocus(anchor, box);
            int sawKeys;
            string picture;
            string text = AdminRun(result, "admin-notice-first.png", out sawKeys, out picture);
            if (text == null) return;
            Console.WriteLine("     key-down events that a hook of a normal program got while that window was typed into: {0} of {1}", sawKeys, AdminKeys.Length);
            Report("the keys \"" + AdminKeys + "\" in the Administrator window: its box holds", text, AdminKeys);

            // Since v0.4.5 vietype tells the user once why Vietnamese does not work in such a
            // window, and notes in its settings that it did.
            Report("vietype's note that it told the user about such a window", before + " before, " + Note() + " after", "absent before, there after");
            if (picture != null) Console.WriteLine("     look at {0}: the notification must be on it", picture);

            // Back in a normal window the next word must come out right.
            if (!TakeFocus(anchor, box)) { Fail("after the Administrator window: no focus"); return; }
            Case("tooi ", "tôi ");
            Case("tieengs vieetj ", "tiếng việt ");

            // The second time the user is not told again.
            Console.WriteLine("-- the same window a second time, after the notification has gone");
            Pump(7000);
            if (!TakeFocus(anchor, box)) { Fail("before the second Administrator window: no focus"); return; }
            text = AdminRun(result, "admin-notice-second.png", out sawKeys, out picture);
            if (text == null) return;
            Report("the keys \"" + AdminKeys + "\" in the Administrator window: its box holds", text, AdminKeys);
            if (picture != null) Console.WriteLine("     look at {0}: no notification must be on it", picture);
            if (!TakeFocus(anchor, box)) { Fail("after the second Administrator window: no focus"); return; }
            Case("tooi ", "tôi ");

            // Vietnamese turned on with a click on vietype's icon while an Administrator
            // window is in front. The click puts the taskbar in front. Until v0.4.6 that made
            // the app forget the Administrator window, so it gave no notification (finding 5
            // of the third audit). The app starts again with no note, and Vietnamese is
            // turned off first.
            Console.WriteLine("-- Vietnamese off, an Administrator window in front, then a click on vietype's icon");
            StopV();
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(SettingsKey.Substring(18), true)) // Software\vietype
                if (k != null) k.DeleteValue("AdminNotice", false);
            StartV();
            while (sinceStart.ElapsedMilliseconds < 12000) Pump(100);
            if (!TakeFocus(anchor, box)) { Fail("before the click on the icon: no focus"); return; }
            PostMessage(FindWindow("VietypeTrayMessageWindow", null), 0x8002, IntPtr.Zero, IntPtr.Zero); // the same as Ctrl+Shift
            Pump(500);
            string onBefore = VietnameseOn();
            before = Note();
            text = AdminRun(result, "admin-notice-tray.png", TrayClick, 4500, out sawKeys, out picture);
            if (text == null) return;
            Report("Vietnamese, set in vietype's settings", onBefore + " before the click, " + VietnameseOn() + " after", "off before the click, on after");
            Report("vietype's note that it told the user about such a window", before + " before, " + Note() + " after", "absent before, there after");
            if (picture != null) Console.WriteLine("     look at {0}: the notification must be on it", picture);
            if (!TakeFocus(anchor, box)) { Fail("after the click on the icon: no focus"); return; }
            Case("tooi ", "tôi ");
        }
        catch (Exception ex) { Fail("Administrator window: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            swallow = true;
            try { if (File.Exists(result)) File.Delete(result); } catch (Exception) { }
        }
    }

    // ---- address bars ----

    static TcpListener server;
    static int port;

    // Answers every address with a small page whose title names the host that was asked for.
    static void StartServer()
    {
        if (server != null) return;
        server = new TcpListener(IPAddress.Loopback, 0);
        server.Start();
        port = ((IPEndPoint)server.LocalEndpoint).Port;
        var t = new Thread(() =>
        {
            try
            {
                while (true)
                {
                    TcpClient c = server.AcceptTcpClient();
                    ThreadPool.QueueUserWorkItem(_ => Serve(c));
                }
            }
            catch (Exception) { }
        });
        t.IsBackground = true;
        t.Start();
    }

    static void Serve(TcpClient c)
    {
        try
        {
            using (c)
            {
                NetworkStream s = c.GetStream();
                s.ReadTimeout = 3000;
                var r = new StreamReader(s, Encoding.ASCII);
                string first = r.ReadLine() ?? "";
                string host = "", line;
                while (!string.IsNullOrEmpty(line = r.ReadLine()))
                    if (line.StartsWith("Host:", StringComparison.OrdinalIgnoreCase)) host = line.Substring(5).Trim();
                int colon = host.IndexOf(':');
                if (colon > 0) host = host.Substring(0, colon);
                bool page = first.StartsWith("GET / ", StringComparison.Ordinal);
                string body = page
                    ? "<!doctype html><meta charset=utf-8><title>vietype-hist|" + host + "|</title><p>History page for the vietype address bar test: " + host + "</p>"
                    : "";
                byte[] b = Encoding.UTF8.GetBytes(body);
                byte[] h = Encoding.ASCII.GetBytes("HTTP/1.1 " + (page ? "200 OK" : "404 Not Found") +
                    "\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: " + b.Length + "\r\nConnection: close\r\n\r\n");
                s.Write(h, 0, h.Length);
                s.Write(b, 0, b.Length);
            }
        }
        catch (Exception) { }
    }

    // UI Automation calls wait for the other program. They run on another thread, so this
    // thread keeps answering its keyboard hook.
    static T OnWorker<T>(Func<T> f, int ms)
    {
        Task<T> task = Task.Run(f);
        var sw = Stopwatch.StartNew();
        while (!task.IsCompleted && sw.ElapsedMilliseconds < ms) Pump(10);
        if (!task.IsCompleted) throw new Lost("UI Automation did not answer in " + ms + " ms");
        if (task.IsFaulted) throw new Lost("UI Automation: " + task.Exception.InnerException.Message);
        return task.Result;
    }

    static AutomationElement omni;

    static string ReadOmni()
    {
        return OnWorker(() =>
        {
            object p;
            if (omni.TryGetCurrentPattern(ValuePattern.Pattern, out p)) return ((ValuePattern)p).Current.Value;
            return "(no value)";
        }, 4000);
    }

    static void CtrlL()
    {
        Key(0x11, false);
        Tap(0x4C);
        Key(0x11, true);
        Pump(250);
    }

    // Opens an address by typing it, so the browser counts it as typed and offers it again.
    static bool Visit(string name, string host)
    {
        CtrlL();
        TypeKeys(host + ":" + port + "/");
        Pump(200);
        Tap(0x0D);
        string ascii = new IdnMapping().GetAscii(host);
        if (WaitTitle("vietype-hist|" + ascii + "|", 8000)) { Pump(300); return true; }
        Fail(name + ": the address " + host + " did not open (in front: \"" + FrontTitle() + "\")");
        return false;
    }

    // Types into the address bar and reads it after each key. Delete then removes a suggestion
    // that is still selected, so what is left is what the user typed.
    static void Omni(string name, string keys, string expected)
    {
        CtrlL();
        var trace = new StringBuilder();
        foreach (char c in keys)
        {
            TypeKeys(c.ToString());
            trace.Append('[').Append(ReadOmni()).Append("] ");
        }
        Tap(0x2E); // Delete
        Pump(250);
        Report(name + " address bar \"" + keys + "\"", ReadOmni(), expected);
        Console.WriteLine("     after each key: " + trace.ToString().Replace(" ", "<filler>"));
        Tap(0x1B);
        Tap(0x1B);
        Pump(200);
    }

    static void AddressBarPart(string which, Form anchor, Control box)
    {
        string exe = Chromium(which);
        if (exe == null) { Console.WriteLine("skip {0} address bar: not installed", which); return; }
        string profile = Path.Combine(Path.GetTempPath(), "vietype-real-bar-" + which.ToLowerInvariant());
        Process browser = null;
        try
        {
            StopV(); // the addresses are typed as they are, with no input method
            StartServer();
            TakeFocus(anchor, box);
            browser = Process.Start(new ProcessStartInfo(exe,
                "--user-data-dir=\"" + profile + "\" " + ChromiumFlags + "--window-size=1000,640 --new-window http://start.test:" + port + "/")
                { UseShellExecute = false });
            if (!WaitTitle("vietype-hist|start.test|", 40000))
            {
                Fail(which + " address bar: the browser did not come to the front (in front: \"" + FrontTitle() + "\")");
                return;
            }
            Pump(1500);
            swallow = false;
            guard = "vietype-hist|";
            Console.WriteLine("-- {0} address bar: history is made by typing each address twice", which);
            string[] hosts = { "tooi.test", "too.test", "tieengs.test", "vieetj.test", "dduwowngf.test", "the.test", "tôi.test", "tiếng.test", "đường.test" };
            for (int round = 0; round < 2; round++)
                foreach (string host in hosts)
                    if (!Visit(which, host)) return;

            IntPtr window = GetForegroundWindow();
            omni = OnWorker(() => AutomationElement.FromHandle(window).FindFirst(TreeScope.Descendants,
                new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Edit)), 20000);
            if (omni == null) { Fail(which + " address bar: UI Automation found no edit field"); return; }
            Console.WriteLine("     the field UI Automation found: \"{0}\"", OnWorker(() => omni.Current.Name, 4000));

            StartV();
            CheckGuard();
            Console.WriteLine("-- {0} address bar with vietype on", which);
            Omni(which, "tooi", "tôi");
            Omni(which, "toois", "tối");
            Omni(which, "tool<i", "tôi");
            Omni(which, "tieengs vieetj", "tiếng việt");
            Omni(which, "dduwowngf", "đường");
            Omni(which, "the best part of Teets ", "the best part of Tết ");
            Omni(which, "too", "tô");
        }
        catch (Lost ex) { Fail(which + " address bar: " + ex.Message); }
        catch (Exception ex) { Fail(which + " address bar: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            guard = null;
            swallow = true;
            ReleaseModifiers();
            KillTree(browser);
            Pump(1500);
            DeleteFolder(profile);
            if (v == null) StartV();
        }
    }

    // ---- Windows 11 Notepad ----

    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc f, IntPtr l);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);

    static string TitleOf(IntPtr h) { var s = new StringBuilder(512); GetWindowText(h, s, s.Capacity); return s.ToString(); }
    static string ClassOf(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, s.Capacity); return s.ToString(); }

    static IntPtr TopWindowWith(string titlePart)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) =>
        {
            if (IsWindowVisible(h) && TitleOf(h).IndexOf(titlePart, StringComparison.Ordinal) >= 0) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    static bool HasChild(IntPtr top, string cls)
    {
        bool has = false;
        EnumChildWindows(top, (h, l) => { if (ClassOf(h) == cls) { has = true; return false; } return true; }, IntPtr.Zero);
        return has;
    }

    static bool BringToFront(IntPtr top)
    {
        for (int i = 0; i < 10 && GetForegroundWindow() != top; i++)
        {
            uint pid;
            uint other = GetWindowThreadProcessId(GetForegroundWindow(), out pid);
            uint me = GetCurrentThreadId();
            if (other != 0 && other != me) AttachThreadInput(me, other, true);
            SetForegroundWindow(top);
            if (other != 0 && other != me) AttachThreadInput(me, other, false);
            Pump(300);
        }
        return GetForegroundWindow() == top;
    }

    static void Chord(ushort vk)
    {
        Key(0x11, false);
        Tap(vk);
        Key(0x11, true);
    }

    // Empties the file, types the keys and reads the text back from the saved file.
    // Enter shows as '|' in both texts.
    static void NotepadCase(string file, int pause, string keys, string expected)
    {
        FileCase("Notepad", file, pause, keys, expected);
    }

    static void FileCase(string app, string file, int pause, string keys, string expected)
    {
        Chord(0x41);  // Ctrl+A
        Tap(0x2E);    // Delete
        Pump(500);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        Report(app + Speed(pause) + " \"" + keys.Replace("\t", "<Tab>") + "\"",
            Saved(file).Replace("\t", "<Tab>"), expected.Replace("\t", "<Tab>"));
    }

    // Saves the file with Ctrl+S and reads it, until two saves gave the same text.
    static string Saved(string file)
    {
        Pump(400);
        string got = null;
        for (int i = 0; i < 6; i++)
        {
            Chord(0x53); // Ctrl+S
            Pump(700);
            string now;
            try { now = File.ReadAllText(file, Encoding.UTF8); }
            catch (IOException) { continue; }
            now = now.Replace("\r\n", "|").Replace('\r', '|').Replace('\n', '|');
            if (now == got) break; // the program has caught up
            got = now;
        }
        return got ?? "(no saved file)";
    }

    // Notepad takes the press of Ctrl and then does not run: the release of Ctrl waits in
    // its queue while the next key is typed. To Notepad's editor Ctrl is still down when
    // the edit for that key arrives. A slow paste with Ctrl+V gives the same state, and so
    // does Alt+Tab into a Notepad that is busy.
    // v0.4.6 sent the edit, its Backspace was Ctrl+Backspace to Notepad, and the word was
    // gone: "một hai ô". Since v0.4.7 the app waits 50 ms for Notepad and then leaves the
    // word as it was typed, "too". That is not "tô", and it deletes nothing. A Backspace
    // typed in that state goes as the real key, behind the release in Notepad's queue.
    // With Alt in place of Ctrl, Alt+Backspace is "undo" to Notepad. Notepad takes a tap of
    // Alt on its own as a move to its menu, so Escape follows the Alt cases.
    static void NotepadModCase(string file, ushort mod, string start, string tail, string expected)
    {
        string name = mod == 0x11 ? "Ctrl" : "Alt";
        Chord(0x41);
        Tap(0x2E);
        Pump(500);
        TypeNow(start);
        Pump(300);
        Key(mod, false);
        Pump(250);
        var held = new List<Process>();
        try
        {
            foreach (Process q in Family(false))
            {
                try { if (NtSuspendProcess(q.Handle) == 0) held.Add(q); }
                catch (Exception) { }
            }
            keyPause = 4;
            Key(mod, true);
            TypeNow(tail);
        }
        finally
        {
            keyPause = 15;
            RawKey(mod, 0, 2);
            for (int i = held.Count - 1; i >= 0; i--)
            {
                try { NtResumeProcess(held[i].Handle); }
                catch (Exception) { }
            }
        }
        if (held.Count == 0) throw new Lost("the program in front could not be stopped");
        if (mod != 0x11) { Pump(300); Tap(0x1B); Pump(300); }
        Report("Notepad, \"" + start + "\", " + name + " pressed, then " + name + " let go and " +
            (tail == "<" ? "Backspace" : "\"" + tail + "\"") + " typed while the program did not run,",
            Saved(file), expected);
    }

    // A second window in another process, for the case with no window in front. Its title
    // shows what its box holds.
    static int FrontBox()
    {
        var form = new Form { Text = "vietype-front-box||", Width = 360, Height = 110, StartPosition = FormStartPosition.Manual, Left = 40, Top = 40 };
        var t = new TextBox { Left = 10, Top = 10, Width = 320 };
        form.Controls.Add(t);
        var timer = new System.Windows.Forms.Timer { Interval = 30 };
        timer.Tick += (s, e) =>
        {
            string title = "vietype-front-box|" + t.Text.Replace(' ', '_') + "|";
            if (form.Text != title) form.Text = title;
        };
        form.Shown += (s, e) => { t.Focus(); timer.Start(); };
        Application.Run(form);
        return 0;
    }

    // While Windows moves the front from one window to another, it names no window in front
    // until the program of the new window has taken the move. Keys typed in that moment go to
    // the new window. The test makes the moment last: it stops the program of the second
    // window and then gives that window the front. Until v0.4.6 the app kept Notepad's editor
    // as its target in that state and sent the keys there as messages (finding 3 of the third
    // audit), so they landed in the window that the user had just left.
    static void NoFrontCase(IntPtr top, string file)
    {
        string self = Process.GetCurrentProcess().MainModule.FileName;
        Process box = null;
        string saved = guard;
        try
        {
            box = Process.Start(new ProcessStartInfo(self, "--front-box") { UseShellExecute = false });
            IntPtr other = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (other == IntPtr.Zero && sw.ElapsedMilliseconds < 10000) { Pump(100); other = TopWindowWith("vietype-front-box|"); }
            if (other == IntPtr.Zero) { Fail("no window in front: the second window did not open, so the case did not run"); return; }
            Pump(300);
            if (!BringToFront(top)) throw new Lost("Notepad did not come back to the front");
            Pump(500);
            Chord(0x41);
            Tap(0x2E);
            Pump(500);
            TypeNow("mootj ");
            Pump(300);
            uint pid;
            uint notepadThread = GetWindowThreadProcessId(top, out pid);
            uint me = GetCurrentThreadId();
            int none = 0;
            bool stopped = false;
            try
            {
                stopped = NtSuspendProcess(box.Handle) == 0;
                if (stopped)
                {
                    AttachThreadInput(me, notepadThread, true);
                    SetForegroundWindow(other);
                    AttachThreadInput(me, notepadThread, false);
                    Pump(100);
                    // The keys go to the stopped window of this test, so no guard applies.
                    // Each key is sent only while Windows still names no window in front.
                    guard = null;
                    foreach (char c in "tooi ")
                    {
                        if (GetForegroundWindow() != IntPtr.Zero) break;
                        TypeNow(c.ToString());
                        none++;
                    }
                }
            }
            finally
            {
                guard = saved;
                if (stopped) NtResumeProcess(box.Handle);
            }
            if (!stopped) throw new Lost("the second window could not be stopped");
            Pump(800);
            string got = TitleOf(other);
            got = got.StartsWith("vietype-front-box|") ? got.Substring(18).TrimEnd('|').Replace('_', ' ') : "(no title)";
            if (none < 5) { Fail("no window in front: Windows named a window in front after " + none + " of 5 keys, so the case did not run"); return; }
            Console.WriteLine("-- no window in front: Notepad held \"một \", then the front moved to a stopped window of the test and \"tooi \" was typed");
            // Windows gives keys typed in that moment to no window: a run with no app gave
            // the second window nothing as well. So only Notepad's text is checked.
            Console.WriteLine("     the window that was coming to the front got \"{0}\"", got);
            if (!BringToFront(top)) throw new Lost("Notepad did not come back to the front");
            Pump(500);
            Report("Notepad still holds", Saved(file), "một ");
        }
        finally
        {
            guard = saved;
            KillTree(box);
            Pump(300);
            if (GetForegroundWindow() != top) BringToFront(top);
        }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr LoadKeyboardLayout(string id, uint flags);
    [DllImport("user32.dll")] static extern bool UnloadKeyboardLayout(IntPtr layout);
    [DllImport("user32.dll")] static extern IntPtr GetKeyboardLayout(uint thread);
    [DllImport("user32.dll")] static extern int GetKeyboardLayoutList(int count, [Out] IntPtr[] list);

    static bool layoutCases;

    // Gives the window another keyboard layout, the way the language switch of Windows does.
    static bool UseLayout(IntPtr top, IntPtr layout)
    {
        uint pid;
        uint thread = GetWindowThreadProcessId(top, out pid);
        if (GetKeyboardLayout(thread) == layout) return true;
        PostMessage(top, 0x0050, IntPtr.Zero, layout); // WM_INPUTLANGCHANGEREQUEST
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < 3000)
        {
            Pump(100);
            if (GetKeyboardLayout(thread) == layout) return true;
        }
        return false;
    }

    // Notepad with other keyboard layouts. The test loads each layout, gives it to Notepad's
    // window, and at the end gives back the layout that was there and unloads what it loaded.
    // The keys are sent by their virtual-key codes, so a line means the same keys on every
    // layout. "[DD]" is the key with that code and "@q" is AltGr with the Q key.
    //   US-International  dead keys: the apostrophe key types nothing, and with the next key
    //                     it gives "é" or "'s"
    //   Greek             letters that are not in the Western code page
    //   French (AZERTY)   the digit row types "&é", AltGr+0 types "@", the key [DD] is the
    //                     dead key "^"
    //   German (QWERTZ)   AltGr+Q types "@", [DB] types "ß", [DC] is the dead key "^"
    //   Polish (programmers)  AltGr with a letter types "ą" or "ł"
    //   Russian           Cyrillic letters
    //   Vietnamese        the Vietnamese layout of Windows: "1" types "ă", "0" types "đ" and
    //                     [DB] types "ư"
    // An expected text that starts with "~" belongs to a line with a dead key. A dead key goes
    // to Notepad as a real key, and with no pause the letters after it can land first. That
    // is a known limit, so a wrong result with no pause prints "limit". Until v0.4.8 the same
    // held for AltGr, so v0.4.7 fails the AltGr lines with no pause.
    // VIETYPE_LAYOUTS (a comma list of layout numbers) runs only those layouts.
    static readonly string[][] Layouts =
    {
        new[] { "00020409", "US-International", "'e tooi 'a it's ok ", "~é tôi á it's ok ", "banj noi ' ok ", "~bạn noi 'ok " },
        new[] { "00000408", "Greek", "abg, dhl ", "αβγ, δηλ " },
        new[] { "0000040C", "French", "tooi 1 2 @0 ok ", "tôi & é @ ok ", "banj owi [DD]a ", "~bạn ơi â " },
        new[] { "00000407", "German", "tooi @q gro[DB] ok ", "tôi @ groß ok ", "[DC]e ok ", "~ê ok " },
        new[] { "00000415", "Polish (programmers)", "m@aka @lato tooi ", "mąka łato tôi " },
        new[] { "00000419", "Russian", "ghbdtn vbh ", "привет мир " },
        new[] { "0000042A", "Vietnamese", "1n 0i t[DB] ", "ăn đi tư " },
    };

    static void NotepadLayoutCases(IntPtr top, string file)
    {
        uint pid;
        uint thread = GetWindowThreadProcessId(top, out pid);
        IntPtr before = GetKeyboardLayout(thread);
        int count = GetKeyboardLayoutList(0, null);
        var had = new IntPtr[count];
        GetKeyboardLayoutList(count, had);
        var loaded = new List<IntPtr>();
        try
        {
            string only = Environment.GetEnvironmentVariable("VIETYPE_LAYOUTS");
            foreach (string[] l in Layouts)
            {
                if (!string.IsNullOrEmpty(only) && Array.IndexOf(only.Split(','), l[0]) < 0) continue;
                IntPtr layout = LoadKeyboardLayout(l[0], 0x80); // KLF_NOTELLSHELL
                if (layout == IntPtr.Zero) { Fail("Notepad: Windows did not load the " + l[1] + " layout"); continue; }
                loaded.Add(layout);
                if (!UseLayout(top, layout)) { Fail("Notepad: its window did not take the " + l[1] + " layout"); continue; }
                Console.WriteLine("-- Notepad with the {0} layout ({1})", l[1], l[0]);
                for (int i = 2; i + 1 < l.Length; i += 2)
                {
                    bool limit = l[i + 1].StartsWith("~");
                    string expected = l[i + 1].TrimStart('~');
                    NotepadCase(file, 15, l[i], expected);
                    if (!limit) { NotepadCase(file, 0, l[i], expected); continue; }
                    Chord(0x41);
                    Tap(0x2E);
                    Pump(500);
                    keyPause = 0;
                    try { TypeKeys(l[i]); }
                    finally { keyPause = 15; }
                    string got = Saved(file);
                    if (got == expected) Report("Notepad" + Speed(0) + " \"" + l[i] + "\"", got, expected);
                    else Console.WriteLine("limit Notepad{0} \"{1}\" -> \"{2}\" (right would be \"{3}\")", Speed(0), l[i], got, expected);
                }
            }
        }
        finally
        {
            bool back = UseLayout(top, before);
            foreach (IntPtr layout in loaded)
                if (Array.IndexOf(had, layout) < 0) UnloadKeyboardLayout(layout);
            Console.WriteLine(back ? "     Notepad has its first keyboard layout again"
                : "FAIL Notepad did not take its first keyboard layout back: check the language in the taskbar");
            if (!back) failures++;
        }
    }

    // Windows 11 Notepad runs a Backspace key at once and inserts typed characters later, so
    // an edit sent as keys came out wrong whenever Notepad was behind ("chả" gave "ảảả").
    // Since v0.4.6 vietype sends it window messages. The test types into a new file of its
    // own in a new tab, saves it, reads it and closes the tab. Other tabs are not touched.
    static void NotepadPart()
    {
        string name = "vietype-real-notepad-" + Process.GetCurrentProcess().Id + ".txt";
        string file = Path.Combine(Path.GetTempPath(), name);
        IntPtr top = IntPtr.Zero;
        bool modern = false;
        try
        {
            File.WriteAllText(file, "");
            Process.Start(new ProcessStartInfo("notepad.exe", "\"" + file + "\"") { UseShellExecute = true });
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 20000) { Pump(200); top = TopWindowWith(name); }
            if (top == IntPtr.Zero) { Fail("Notepad: no window for " + name + ", so this part did not run"); return; }
            modern = HasChild(top, "RichEditD2DPT");
            if (!modern) { Console.WriteLine("skip Notepad: this is not the Notepad of Windows 11"); return; }
            if (!BringToFront(top)) { Fail("Notepad: its window did not come to the front, so this part did not run"); return; }
            Pump(900);
            Console.WriteLine("-- Notepad of Windows 11: window class {0}, editor class RichEditD2DPT", FrontClass());
            swallow = false;
            guard = name;

            // VIETYPE_ALT_REPEAT=n runs only the Alt case, n times (to look for a rare result).
            string repeat = Environment.GetEnvironmentVariable("VIETYPE_ALT_REPEAT");
            if (!string.IsNullOrEmpty(repeat))
            {
                for (int r = int.Parse(repeat); r > 0; r--) NotepadModCase(file, 0x12, "mootj hai to", "o", "một hai too");
                return;
            }
            // With VIETYPE_LAYOUTS set, only the layout cases run.
            if (string.IsNullOrEmpty(Environment.GetEnvironmentVariable("VIETYPE_LAYOUTS"))) NotepadCases(top, file);
            if (layoutCases) NotepadLayoutCases(top, file);

            // The Find box of Notepad is a box of the same toolkit and has no window of its own.
            Chord(0x46); // Ctrl+F
            Pump(900);
            Console.WriteLine("-- Notepad's Find box: focus class {0}", FocusClass());
            BoxCases("Notepad's Find box", true);
            Chord(0x41); // Ctrl+A and Delete: the box keeps no text of the test
            Tap(0x2E);
            Pump(300);
            Tap(0x1B);   // Escape closes the Find box
            Pump(400);
        }
        catch (Lost ex) { Fail("Notepad: " + ex.Message); }
        catch (Exception ex) { Fail("Notepad: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            try
            {
                if (top != IntPtr.Zero && !modern) PostMessage(top, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE; the file is unchanged
                else if (top != IntPtr.Zero && FrontTitle().IndexOf(name, StringComparison.Ordinal) >= 0)
                {
                    guard = name;
                    Chord(0x53); // Ctrl+S, so that closing the tab asks nothing
                    Pump(700);
                    Chord(0x57); // Ctrl+W closes this tab only
                    Pump(700);
                }
                else if (top != IntPtr.Zero) Console.WriteLine("     the tab {0} is still open in Notepad: close it by hand", name);
            }
            catch (Exception) { }
            guard = null;
            swallow = true;
            ReleaseModifiers();
            try { File.Delete(file); } catch (Exception) { }
            Pump(500);
        }
    }

    // The ordinary cases of the Notepad part, in its own tab.
    static void NotepadCases(IntPtr top, string file)
    {
        NotepadCase(file, 15, FastKeys, FastText);
        NotepadCase(file, 0, FastKeys, FastText);
        NotepadCase(file, 15, "tool<i ko|mootj\thai. ", "tôi không|một\thai. ");
        NotepadCase(file, 0, "tool<i ko|mootj\thai. ", "tôi không|một\thai. ");
        NotepadCase(file, 15, "Xin chaof, Vieetj Nam: 100 ddieemr.", "Xin chào, Việt Nam: 100 điểm.");
        NotepadCase(file, 0, "Xin chaof, Vieetj Nam: 100 ddieemr.", "Xin chào, Việt Nam: 100 điểm.");
        NotepadCase(file, 0, "Tooi sinh nawm 1999, OK. ", "Tôi sinh năm 1999, OK. ");
        NotepadCase(file, 15, "tooi!", "tooi");
        NotepadCase(file, 15, "I need to test this now ", "I need to test this now ");
        stopTree = false;
        NotepadCase(file, Stopped, ShortKeys, ShortText);
        NotepadCase(file, Stopped, "tool<i ko|mootj\thai. ", "tôi không|một\thai. ");
        // Shift held for whole words, so each edit arrives while Shift is down.
        NotepadCase(file, 15, "{toois} {dd}i {dduwowngf} ", "TỐI Đi ĐƯỜNG ");
        NotepadCase(file, 0, "{toois} {dd}i {dduwowngf} ", "TỐI Đi ĐƯỜNG ");
        NotepadCase(file, Stopped, "{toois} {dd}i {dduwowngf} ", "TỐI Đi ĐƯỜNG ");
        NotepadCase(file, 15, "mootj{|}hai{<}", "một|ha");
        // Ctrl tapped inside a word: the edit after it waits until Notepad has taken the release.
        NotepadCase(file, 15, "mootj hai to^oi ", "một hai tôi ");
        NotepadCase(file, 0, "mootj hai to^oi ", "một hai tôi ");
        NotepadModCase(file, 0x11, "mootj hai to", "o", "một hai too");
        NotepadModCase(file, 0x11, "mootj hai ba", "<", "một hai b");
        NotepadModCase(file, 0x12, "mootj hai to", "o", "một hai too");
        NotepadModCase(file, 0x12, "mootj hai ba", "<", "một hai b");
        NoFrontCase(top, file);
    }

    // ---- more kinds of text box, each with lines typed with no pause ----

    [StructLayout(LayoutKind.Sequential)]
    struct GUITHREADINFO { public int cbSize, flags; public IntPtr active, focus, capture, menuOwner, moveSize, caret; public int l, t, r, b; }
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);

    // The window class of the control with the keyboard focus, which is what the app sees.
    static string FocusClass()
    {
        uint pid;
        uint thread = GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        var g = new GUITHREADINFO();
        g.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
        return GetGUIThreadInfo(thread, ref g) && g.focus != IntPtr.Zero ? ClassOf(g.focus) : "(none)";
    }

    // What the control with the keyboard focus holds, through UI Automation.
    static string FocusedText()
    {
        return OnWorker(() =>
        {
            AutomationElement e = AutomationElement.FocusedElement;
            if (e == null) return "(no focused element)";
            object p;
            if (e.TryGetCurrentPattern(ValuePattern.Pattern, out p)) return ((ValuePattern)p).Current.Value;
            if (e.TryGetCurrentPattern(TextPattern.Pattern, out p)) return ((TextPattern)p).DocumentRange.GetText(4000);
            return "(the focused element has no value)";
        }, 5000);
    }

    static string Speed(int pause)
    {
        return pause == 0 ? ", no pause between keys," : pause == Stopped ? ", typed while the program did not run," : "";
    }

    // Empties the box with the focus, types into it and reads it through UI Automation,
    // until two readings in a row are the same.
    static void BoxCase(string what, int pause, string keys, string expected)
    {
        Chord(0x41); // Ctrl+A
        Tap(0x2E);   // Delete
        Pump(400);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        string got = null;
        for (int i = 0; i < 8; i++)
        {
            Pump(350);
            string now = FocusedText();
            if (now == got) break;
            got = now;
        }
        Report(what + Speed(pause) + " \"" + keys + "\"", got, expected);
    }

    const string ShortKeys = "banj owi, banj test giufm minhf file ";
    const string ShortText = "bạn ơi, bạn test giùm mình file ";
    const string MixKeys = "Tooi sinh nawm 1999, OK. ";
    const string MixText = "Tôi sinh năm 1999, OK. ";

    static void BoxCases(string what, bool stop)
    {
        BoxCase(what, 15, ShortKeys, ShortText);
        BoxCase(what, 0, ShortKeys, ShortText);
        BoxCase(what, 0, MixKeys, MixText);
        BoxCase(what, 0, "tool<i ko. ", "tôi không. ");
        BoxCase(what, 15, "tooi!", "tooi");
        if (stop)
        {
            BoxCase(what, Stopped, ShortKeys, ShortText);
            BoxCase(what, Stopped, "tool<i ko. ", "tôi không. ");
        }
    }

    // The search box of a File Explorer window that shows an empty folder of the test.
    // No Enter is typed, so Explorer keeps nothing in its search history.
    static void ExplorerPart()
    {
        string name = "vietype-real-explorer-" + Process.GetCurrentProcess().Id;
        string folder = Path.Combine(Path.GetTempPath(), name);
        IntPtr top = IntPtr.Zero;
        try
        {
            Directory.CreateDirectory(folder);
            Process.Start(new ProcessStartInfo("explorer.exe", "\"" + folder + "\"") { UseShellExecute = true });
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 20000) { Pump(200); top = TopWindowWith(name); }
            if (top == IntPtr.Zero) { Fail("Explorer: no window for " + name + ", so this part did not run"); return; }
            if (!BringToFront(top)) { Fail("Explorer: its window did not come to the front, so this part did not run"); return; }
            Pump(1500);
            swallow = false;
            guard = name;
            Chord(0x45); // Ctrl+E: the search box
            Pump(900);
            Console.WriteLine("-- Explorer search box: window class {0}, focus class {1}", FrontClass(), FocusClass());
            BoxCases("Explorer search box", false);
        }
        catch (Lost ex) { Fail("Explorer: " + ex.Message); }
        catch (Exception ex) { Fail("Explorer: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            if (top != IntPtr.Zero) PostMessage(top, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
            Pump(1500);
            DeleteFolder(folder);
        }
    }

    // The same lines in tests\real-window\rich.html: a box with several lines and a box that
    // the page edits itself (contenteditable), the kind a chat page has.
    static void RichCase(string what, int field, int pause, string keys, string expected)
    {
        Tap(0x1B);
        Pump(40);
        Tap(0x71); // F2
        Pump(250);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        string got = null;
        for (int i = 0; i < 12; i++)
        {
            Pump(350);
            string now = Field(field);
            if (now == got) break;
            got = now;
        }
        Report(what + Speed(pause) + " \"" + keys + "\"", got, expected);
    }

    static void RichPart(string name, Func<Process> start, Action after)
    {
        Process browser = null;
        try
        {
            browser = start();
            if (browser == null) return;
            if (!WaitTitle("vietype-rich|a|", 40000))
            {
                Fail(name + ": the test page did not come to the front (in front: \"" + FrontTitle() + "\"), so this part did not run");
                return;
            }
            Pump(800);
            swallow = false;
            guard = "vietype-rich|";
            Console.WriteLine("-- {0}: box with several lines", name);
            string a = name + ", box with several lines";
            RichCase(a, 2, 15, FastKeys, FastText);
            RichCase(a, 2, 0, FastKeys, FastText);
            RichCase(a, 2, 0, "tool<i ko|mootj hai. ", "tôi không~một hai. ");
            RichCase(a, 2, 0, MixKeys, MixText);
            RichCase(a, 2, 15, "tooi!", "tooi");
            stopTree = true;
            RichCase(a, 2, Stopped, ShortKeys, ShortText);
            RichCase(a, 2, Stopped, "tool<i ko|mootj hai. ", "tôi không~một hai. ");

            Tap(0x1B);
            Tap(0x78); // F9
            if (!WaitTitle("vietype-rich|r|", 5000)) { Fail(name + ": the page did not move to its second box"); return; }
            Pump(400);
            Console.WriteLine("-- {0}: box that the page edits itself", name);
            string r = name + ", box that the page edits";
            RichCase(r, 3, 15, FastKeys, FastText);
            RichCase(r, 3, 0, FastKeys, FastText);
            RichCase(r, 3, 0, "tool<i ko. ", "tôi không. ");
            RichCase(r, 3, 0, MixKeys, MixText);
            RichCase(r, 3, 15, "tooi!", "tooi");
            RichCase(r, 3, Stopped, ShortKeys, ShortText);
            RichCase(r, 3, Stopped, "tool<i ko. ", "tôi không. ");
        }
        catch (Lost ex) { Fail(name + ": " + ex.Message); }
        catch (Exception ex) { Fail(name + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            KillTree(browser);
            if (after != null) after();
            Pump(1500);
        }
    }

    // Visual Studio Code, which stands for the editors built on Electron. It runs with a
    // throwaway profile and no extensions, and edits a file of the test. It runs twice: with the
    // editor's EditContext input on and off (editor.experimentalEditContextEnabled), because the
    // Chromium EditContext changes how the editor takes Backspace and characters (roadmap P1).
    static void VsCodePart(bool editContext)
    {
        string local = Environment.GetEnvironmentVariable("LOCALAPPDATA") ?? "";
        string pf = Environment.GetEnvironmentVariable("ProgramFiles") ?? "";
        string exe = Path.Combine(local, @"Programs\Microsoft VS Code\Code.exe");
        if (!File.Exists(exe)) exe = Path.Combine(pf, @"Microsoft VS Code\Code.exe");
        if (!File.Exists(exe)) { Console.WriteLine("skip VS Code: not installed"); return; }
        int id = Process.GetCurrentProcess().Id;
        string name = "vietype-real-vscode-" + (editContext ? "ec-" : "") + id + ".txt";
        string label = editContext ? "VS Code, EditContext on" : "VS Code, EditContext off";
        string file = Path.Combine(Path.GetTempPath(), name);
        string profile = Path.Combine(Path.GetTempPath(), "vietype-real-vscode-profile");
        Process code = null;
        try
        {
            DeleteFolder(profile);
            Directory.CreateDirectory(Path.Combine(profile, @"data\User"));
            // No updates, no telemetry and no start page. The editor's own settings stay as shipped.
            File.WriteAllText(Path.Combine(profile, @"data\User\settings.json"),
                "{ \"update.mode\": \"none\", \"telemetry.telemetryLevel\": \"off\", \"workbench.startupEditor\": \"none\", " +
                "\"security.workspace.trust.enabled\": false, \"extensions.autoCheckUpdates\": false, \"extensions.autoUpdate\": false, " +
                "\"workbench.enableExperiments\": false, \"window.restoreWindows\": \"none\", \"files.autoSave\": \"off\", " +
                "\"editor.experimentalEditContextEnabled\": " + (editContext ? "true" : "false") + " }");
            File.WriteAllText(file, "");
            code = Process.Start(new ProcessStartInfo(exe,
                "--user-data-dir \"" + Path.Combine(profile, "data") + "\" --extensions-dir \"" + Path.Combine(profile, "ext") + "\" " +
                "--disable-extensions --disable-workspace-trust --disable-updates --skip-welcome --skip-release-notes --new-window \"" + file + "\"")
                { UseShellExecute = false });
            if (!WaitTitle(name, 60000)) { Fail(label + ": its window did not come to the front (in front: \"" + FrontTitle() + "\"), so this part did not run"); return; }
            Pump(4000);
            swallow = false;
            guard = name;
            Chord(0x31); // Ctrl+1: the editor, whatever panel had the focus
            Pump(600);
            Console.WriteLine("-- " + label + " {0}: window class {1}, focus class {2}", FileVersionInfo.GetVersionInfo(exe).FileVersion, FrontClass(), FocusClass());
            FileCase(label, file, 15, FastKeys, FastText);
            FileCase(label, file, 0, FastKeys, FastText);
            FileCase(label, file, 0, MixKeys, MixText);
            FileCase(label, file, 0, "tool<i ko. ", "tôi không. ");
            FileCase(label, file, 15, "tooi!", "tooi");
            stopTree = true;
            FileCase(label, file, Stopped, ShortKeys, ShortText);
            FileCase(label, file, Stopped, "tool<i ko. ", "tôi không. ");
        }
        catch (Lost ex) { Fail(label + ": " + ex.Message); }
        catch (Exception ex) { Fail(label + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            KillTree(code);
            KillByFolder("Code", profile);
            Pump(1500);
            DeleteFolder(profile);
            try { File.Delete(file); } catch (Exception) { }
        }
    }

    // Microsoft Word, through its own automation interface. The test makes a new document,
    // never saves it and closes it at the end. Each line starts with a capital, so Word's
    // AutoCorrect has nothing to change.
    static void WordPart()
    {
        Type type = Type.GetTypeFromProgID("Word.Application");
        if (type == null) { Console.WriteLine("skip Word: not installed"); return; }
        string name = "vietype-real-word-" + Process.GetCurrentProcess().Id;
        dynamic word = null, doc = null;
        try
        {
            word = Activator.CreateInstance(type);
            word.DisplayAlerts = 0;
            word.Visible = true;
            doc = word.Documents.Add();
            word.ActiveWindow.Caption = name;
            IntPtr top = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 30000) { Pump(300); top = TopWindowWith(name); }
            if (top == IntPtr.Zero) { Fail("Word: no window for " + name + ", so this part did not run"); return; }
            if (!BringToFront(top)) { Fail("Word: its window did not come to the front, so this part did not run"); return; }
            Pump(1500);
            swallow = false;
            guard = name;
            Console.WriteLine("-- Word {0}: window class {1}, focus class {2}", (string)word.Version, FrontClass(), FocusClass());
            string keys = "B" + FastKeys.Substring(1), text = "B" + FastText.Substring(1);
            WordCase(doc, 15, keys, text);
            WordCase(doc, 0, keys, text);
            WordCase(doc, 0, MixKeys, MixText);
            WordCase(doc, 0, "Tool<i ko. ", "Tôi không. ");
            WordCase(doc, 15, "Tooi!", "Tooi");
            stopTree = false;
            WordCase(doc, Stopped, "B" + ShortKeys.Substring(1), "B" + ShortText.Substring(1));
            WordCase(doc, Stopped, "Tool<i ko. ", "Tôi không. ");
        }
        catch (Lost ex) { Fail("Word: " + ex.Message); }
        catch (Exception ex) { Fail("Word: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            try { if (doc != null) doc.Close(0); } catch (Exception) { }                           // 0: do not save
            try { if (word != null && (int)word.Documents.Count == 0) word.Quit(0); } catch (Exception) { }
            Pump(1000);
        }
    }

    static void WordCase(dynamic doc, int pause, string keys, string expected)
    {
        doc.Content.Delete();
        Tap(0x1B); // Word empties the document without a key, so this key ends the app's word
        Pump(400);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        string got = null;
        for (int i = 0; i < 8; i++)
        {
            Pump(400);
            string now = (string)doc.Content.Text;
            if (now == got) break;
            got = now;
        }
        // Word ends every document with a paragraph mark.
        if (got != null && got.EndsWith("\r", StringComparison.Ordinal)) got = got.Substring(0, got.Length - 1);
        Report("Word" + Speed(pause) + " \"" + keys + "\"", got, expected);
    }

    // ---- editors that web programs are built on, on their public demo pages ----

    // A chat page does not use the plain box of rich.html. It runs an editor library that
    // takes each key and writes the text itself. This part types into the public demo page
    // of each library, in the WebView2 host. It needs the internet, so it runs only when
    // VIETYPE_PARTS names "editors". A page that does not load or has changed is a skip.
    static readonly string[][] Editors =
    {
        new[] { "Lexical", "https://playground.lexical.dev/?emptyEditor=true", "div[contenteditable=\"true\"]" },
        new[] { "Slate", "https://www.slatejs.org/examples/plaintext", "[data-slate-editor]" },
        new[] { "ProseMirror", "https://prosemirror.net/examples/basic/", ".ProseMirror" },
        new[] { "CKEditor 5", "https://ckeditor.com/docs/ckeditor5/latest/examples/builds/classic-editor.html", ".ck-editor__editable" },
        new[] { "TinyMCE", "https://www.tiny.cloud/docs/tinymce/latest/basic-example/", "body#tinymce" },
        new[] { "Quill", "https://quilljs.com/", ".ql-editor" },
        new[] { "Draft.js", "https://draftjs.org/", ".public-DraftEditor-content" },
        new[] { "CodeMirror 6", "https://codemirror.net/", ".cm-content" },
    };

    static void LiveCase(string what, int pause, string keys, string expected)
    {
        Chord(0x41); // Ctrl+A
        Tap(0x2E);   // Delete
        Pump(500);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        string got = null;
        for (int i = 0; i < 12; i++)
        {
            Pump(350);
            string now = Field(2);
            if (now == got) break;
            got = now;
        }
        // An editor may end its text with an empty line, and may drop a space at the end.
        Report(what + Speed(pause) + " \"" + keys + "\"", (got ?? "").TrimEnd(' ', '~'), expected.TrimEnd());
    }

    static void EditorsPart()
    {
        string host = Path.Combine(dl, @"webview2\host\webhost.exe");
        if (!File.Exists(host)) { Console.WriteLine("skip editors: the WebView2 host is not built"); return; }
        int id = Process.GetCurrentProcess().Id;
        string script = Path.Combine(Path.GetTempPath(), "vietype-real-live-" + id + ".js");
        string data = Path.Combine(Path.GetTempPath(), "vietype-real-live");
        string only = Environment.GetEnvironmentVariable("VIETYPE_EDITORS"); // for example "Lexical,Quill"
        foreach (string[] ed in Editors)
        {
            if (!string.IsNullOrEmpty(only) && only.IndexOf(ed[0], StringComparison.OrdinalIgnoreCase) < 0) continue;
            Process web = null;
            try
            {
                TakeFocus(stageForm, stageBox);
                DeleteFolder(data);
                File.WriteAllText(script, File.ReadAllText(Path.Combine(kit, "live.js")).Replace("%SELECTOR%", ed[2].Replace("'", "\\'")));
                web = Process.Start(new ProcessStartInfo(host, "\"" + ed[1] + "\" \"" + data + "\" \"" + script + "\"") { UseShellExecute = false });
                if (!WaitTitle("vietype-live|r|", 60000))
                {
                    Console.WriteLine("skip {0}: its page {1} did not give the editor (in front: \"{2}\")", ed[0], ed[1], FrontTitle());
                    continue;
                }
                Pump(2500);
                swallow = false;
                guard = "vietype-live-host";
                stopTree = true;
                Console.WriteLine("-- {0}, {1}", ed[0], ed[1]);
                LiveCase(ed[0], 15, FastKeys, FastText);
                LiveCase(ed[0], 0, FastKeys, FastText);
                LiveCase(ed[0], 0, "tool<i ko. ", "tôi không. ");
                LiveCase(ed[0], 0, MixKeys, MixText);
                LiveCase(ed[0], 15, "tooi!", "tooi");
                LiveCase(ed[0], Stopped, ShortKeys, ShortText);
                LiveCase(ed[0], Stopped, "tool<i ko. ", "tôi không. ");
            }
            catch (Lost ex) { Fail(ed[0] + ": " + ex.Message); }
            catch (Exception ex) { Fail(ed[0] + ": " + ex.GetType().Name + ": " + ex.Message); }
            finally
            {
                keyPause = 15;
                guard = null;
                swallow = true;
                ReleaseModifiers();
                KillTree(web);
                Pump(1500);
                DeleteFolder(data);
                try { File.Delete(script); } catch (Exception) { }
            }
        }
    }

    // ---- classic text boxes of Windows, in a process of their own ----

    // "real-window-test.exe --boxes" shows a rich text box (the RichEdit control that many
    // older programs use) and a plain box with several lines. They are in a second process,
    // so the test can stop that process while it types. The title carries the state, as on
    // the test page: vietype-box|<r or e>|<rich box>|<plain box>|.
    static int BoxHost()
    {
        var f = new Form { Text = "vietype-box|-|||", Width = 560, Height = 360, TopMost = true, KeyPreview = true };
        var rich = new RichTextBox { Dock = DockStyle.Top, Height = 140 };
        var edit = new TextBox { Dock = DockStyle.Fill, Multiline = true, AcceptsReturn = true };
        f.Controls.Add(edit);
        f.Controls.Add(rich);
        Func<string, string> u = t => t.Replace("\r\n", "~").Replace('\n', '~').Replace('|', '/').Replace(' ', '_');
        var timer = new System.Windows.Forms.Timer { Interval = 80 };
        timer.Tick += (o, e) =>
        {
            string now = "vietype-box|" + (rich.Focused ? "r" : edit.Focused ? "e" : "-") + "|" + u(rich.Text) + "|" + u(edit.Text) + "|";
            if (f.Text != now) f.Text = now;
        };
        f.KeyDown += (o, e) =>
        {
            if (e.KeyCode == Keys.F9) { if (rich.Focused) edit.Focus(); else rich.Focus(); e.Handled = true; }
            if (e.KeyCode == Keys.F2) { if (rich.Focused) rich.Clear(); else edit.Clear(); e.Handled = true; }
        };
        f.Shown += (o, e) => { f.Activate(); rich.Focus(); timer.Start(); };
        Application.Run(f);
        return 0;
    }

    // "real-window-test.exe --wpf" shows the two text boxes of WPF, the toolkit of many
    // Windows programs written in .NET: a plain box and a rich text box. The title is
    // vietype-wpf|<e or r>|<plain box>|<rich box>|.
    static int WpfHost()
    {
        var w = new System.Windows.Window { Title = "vietype-wpf|-|||", Width = 560, Height = 360, Topmost = true };
        var grid = new System.Windows.Controls.Grid();
        grid.RowDefinitions.Add(new System.Windows.Controls.RowDefinition());
        grid.RowDefinitions.Add(new System.Windows.Controls.RowDefinition());
        var plain = new System.Windows.Controls.TextBox { AcceptsReturn = true, TextWrapping = System.Windows.TextWrapping.Wrap };
        var rich = new System.Windows.Controls.RichTextBox();
        System.Windows.Controls.Grid.SetRow(rich, 1);
        grid.Children.Add(plain);
        grid.Children.Add(rich);
        w.Content = grid;
        Func<string, string> u = t => t.Replace("\r\n", "~").Replace('\n', '~').Replace('|', '/').Replace(' ', '_');
        var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(80) };
        timer.Tick += (o, e) =>
        {
            string doc = new System.Windows.Documents.TextRange(rich.Document.ContentStart, rich.Document.ContentEnd).Text;
            if (doc.EndsWith("\r\n", StringComparison.Ordinal)) doc = doc.Substring(0, doc.Length - 2); // the end of the last paragraph
            string now = "vietype-wpf|" + (plain.IsKeyboardFocused ? "e" : rich.IsKeyboardFocused ? "r" : "-") + "|" + u(plain.Text) + "|" + u(doc) + "|";
            if (w.Title != now) w.Title = now;
        };
        w.PreviewKeyDown += (o, e) =>
        {
            if (e.Key == System.Windows.Input.Key.F9) { if (plain.IsKeyboardFocused) rich.Focus(); else plain.Focus(); e.Handled = true; }
            if (e.Key == System.Windows.Input.Key.F2)
            {
                if (plain.IsKeyboardFocused) plain.Clear(); else rich.Document.Blocks.Clear();
                e.Handled = true;
            }
        };
        w.Loaded += (o, e) => { w.Activate(); plain.Focus(); timer.Start(); };
        new System.Windows.Application().Run(w);
        return 0;
    }

    // Two boxes in a second process of this program: starts it, types into the first box,
    // moves to the second with F9 and types the same lines.
    static void TwoBoxPart(string part, string arg, string prefix, string first, string firstName, string second, string secondName)
    {
        Process host = null;
        try
        {
            host = Process.Start(new ProcessStartInfo(Application.ExecutablePath, arg) { UseShellExecute = false });
            if (!WaitTitle(prefix + first + "|", 15000))
            {
                IntPtr top = TopWindowWith(prefix);
                if (top != IntPtr.Zero) BringToFront(top);
                if (!WaitTitle(prefix + first + "|", 5000)) { Fail(part + ": the window did not come to the front, so this part did not run"); return; }
            }
            Pump(500);
            swallow = false;
            guard = prefix;
            stopTree = false;
            Console.WriteLine("-- {0}: focus class {1}", firstName, FocusClass());
            BoxWindowCases(firstName, 2);
            Tap(0x1B);
            Tap(0x78); // F9
            if (!WaitTitle(prefix + second + "|", 5000)) { Fail(part + ": the focus did not move to the second box"); return; }
            Pump(300);
            Console.WriteLine("-- {0}: focus class {1}", secondName, FocusClass());
            BoxWindowCases(secondName, 3);
        }
        catch (Lost ex) { Fail(part + ": " + ex.Message); }
        catch (Exception ex) { Fail(part + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            KillTree(host);
            Pump(800);
        }
    }

    // ---- a box of the Qt toolkit, in VLC ----

    // Qt draws its own boxes. VLC is a Qt program that many PCs have: Ctrl+N opens its "Open
    // Media" window with a box for an address. The test types there and never presses Enter,
    // so VLC opens nothing. VLC starts with --ignore-config and is killed at the end, so it
    // writes no settings.
    static void QtPart()
    {
        string exe = Path.Combine(Environment.GetEnvironmentVariable("ProgramFiles") ?? "", @"VideoLAN\VLC\vlc.exe");
        if (!File.Exists(exe)) exe = Path.Combine(Environment.GetEnvironmentVariable("ProgramFiles(x86)") ?? "", @"VideoLAN\VLC\vlc.exe");
        if (!File.Exists(exe)) { Console.WriteLine("skip Qt: VLC is not installed"); return; }
        Process vlc = null;
        try
        {
            vlc = Process.Start(new ProcessStartInfo(exe, "--ignore-config --no-qt-privacy-ask --no-qt-updates-notif --no-one-instance --no-playlist-autostart") { UseShellExecute = false });
            IntPtr top = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 30000)
            {
                Pump(300);
                vlc.Refresh();
                if (vlc.HasExited) { Console.WriteLine("skip Qt: VLC ended at once"); return; }
                top = vlc.MainWindowHandle;
            }
            if (top == IntPtr.Zero) { Fail("Qt: VLC showed no window, so this part did not run"); return; }
            if (!BringToFront(top)) { Fail("Qt: the VLC window did not come to the front, so this part did not run"); return; }
            Pump(1500);
            string main = FrontTitle();
            swallow = false;
            guard = main;
            Chord(0x4E); // Ctrl+N: Open Media, with the focus in the address box
            guard = null;
            string dialog = main;
            sw.Restart();
            while (sw.ElapsedMilliseconds < 8000)
            {
                Pump(200);
                uint pid;
                GetWindowThreadProcessId(GetForegroundWindow(), out pid);
                dialog = FrontTitle();
                if (pid == (uint)vlc.Id && dialog != main && dialog.Length > 0) break;
            }
            if (dialog == main || dialog.Length == 0) { Fail("Qt: VLC did not open its Open Media window (in front: \"" + FrontTitle() + "\")"); return; }
            Pump(800);
            guard = dialog;
            stopTree = false;
            Console.WriteLine("-- Qt box in VLC {0}, window \"{1}\": window class {2}, focus class {3}",
                FileVersionInfo.GetVersionInfo(exe).ProductVersion, dialog, FrontClass(), FocusClass());
            BoxCases("Qt box in VLC", true);
        }
        catch (Lost ex) { Fail("Qt: " + ex.Message); }
        catch (Exception ex) { Fail("Qt: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            try { if (vlc != null && !vlc.HasExited) vlc.Kill(); } catch (Exception) { }
            Pump(800);
        }
    }

    static void BoxWindowCases(string what, int field)
    {
        RichCase(what, field, 15, FastKeys, FastText);
        RichCase(what, field, 0, FastKeys, FastText);
        RichCase(what, field, 0, "tool<i ko|mootj hai. ", "tôi không~một hai. ");
        RichCase(what, field, 0, MixKeys, MixText);
        RichCase(what, field, 15, "tooi!", "tooi");
        RichCase(what, field, Stopped, ShortKeys, ShortText);
        RichCase(what, field, Stopped, "tool<i ko|mootj hai. ", "tôi không~một hai. ");
    }

    // ---- Excel, through its own automation interface ----

    // The test makes a new workbook, never saves it and closes it at the end. Each case types
    // into a cell and ends with Enter. The last case has a cell above it with a text that
    // starts with the same letters, so Excel offers to complete the entry while the keys come.
    static void ExcelPart()
    {
        Type type = Type.GetTypeFromProgID("Excel.Application");
        if (type == null) { Console.WriteLine("skip Excel: not installed"); return; }
        string name = "vietype-real-excel-" + Process.GetCurrentProcess().Id;
        dynamic excel = null, book = null;
        try
        {
            excel = Activator.CreateInstance(type);
            excel.DisplayAlerts = false;
            excel.Visible = true;
            book = excel.Workbooks.Add();
            excel.ActiveWindow.Caption = name;
            IntPtr top = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 30000) { Pump(300); top = TopWindowWith(name); }
            if (top == IntPtr.Zero) { Fail("Excel: no window for " + name + ", so this part did not run"); return; }
            if (!BringToFront(top)) { Fail("Excel: its window did not come to the front, so this part did not run"); return; }
            Pump(1500);
            swallow = false;
            guard = name;
            stopTree = false;
            Console.WriteLine("-- Excel {0}: window class {1}, focus class {2}", (string)excel.Version, FrontClass(), FocusClass());
            string keys = "B" + FastKeys.Substring(1), text = "B" + FastText.Substring(1);
            ExcelCase(excel, null, 15, keys, text);
            ExcelCase(excel, null, 0, keys, text);
            ExcelCase(excel, null, 0, MixKeys, MixText);
            ExcelCase(excel, null, 0, "Tool<i ko. ", "Tôi không. ");
            ExcelCase(excel, null, 15, "Tooi!", "Tooi");
            ExcelCase(excel, null, Stopped, "B" + ShortKeys.Substring(1), "B" + ShortText.Substring(1));
            ExcelCase(excel, "banh mi", 15, "banj owi ", "bạn ơi ");
            ExcelCase(excel, "banh mi", 0, "banj owi ", "bạn ơi ");
            ExcelKeyTiming(excel);
        }
        catch (Lost ex) { Fail("Excel: " + ex.Message); }
        catch (Exception ex) { Fail("Excel: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            try { if (book != null) book.Close(false); } catch (Exception) { }
            try { if (excel != null && (int)excel.Workbooks.Count == 0) excel.Quit(); } catch (Exception) { }
            Pump(1000);
        }
    }

    // above: a text for the cell over the one that is typed into, or null.
    static void ExcelCase(dynamic excel, string above, int pause, string keys, string expected)
    {
        excel.ActiveSheet.Cells.Clear();
        if (above != null) excel.ActiveSheet.Range("A1").Value2 = above;
        string cell = above == null ? "A1" : "A2";
        excel.ActiveSheet.Range(cell).Select();
        Tap(0x1B); // ends the app's word: Excel was emptied without a key
        Pump(400);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        Pump(300);
        Tap(0x0D); // Enter puts the text into the cell
        string got = null;
        for (int i = 0; i < 8; i++)
        {
            Pump(400);
            string now;
            try { now = Convert.ToString((object)excel.ActiveSheet.Range(cell).Value2); }
            catch (COMException) { continue; } // Excel is still in the cell
            if (now == got) break;
            got = now;
        }
        Report("Excel" + (above == null ? "" : ", with \"" + above + "\" in the cell above,") + Speed(pause) + " \"" + keys + "\"", got, expected);
    }

    // Measures how long SendInput takes per key event while an Excel cell is in edit mode and
    // vietype runs (roadmap P5). SendInput returns only after the low-level hooks have answered,
    // so this is vietype's own time per key event. Escape leaves the cell empty afterwards.
    static void ExcelKeyTiming(dynamic excel)
    {
        const string sample = "banj owi test giufm minhf file duowis ddaay xem cos caanf fix gif khoong ";
        const int pairs = 200;
        excel.ActiveSheet.Cells.Clear();
        excel.ActiveSheet.Range("A1").Select();
        Tap(0x1B);
        Pump(400);
        Tap(0x71); // F2 puts cell A1 into edit mode
        Pump(300);
        var times = new double[pairs * 2];
        int inputSize = Marshal.SizeOf(typeof(INPUT));
        var ev = new INPUT[1];
        ev[0].type = 1;
        var sw = new Stopwatch();
        int n = 0;
        for (int i = 0; i < pairs; i++)
        {
            CheckGuard();
            char c = sample[i % sample.Length];
            ushort vk = c == ' ' ? (ushort)0x20 : (ushort)char.ToUpperInvariant(c);
            ev[0].u.ki = new KEYBDINPUT { wVk = vk, wScan = 0, dwFlags = 0 };
            sw.Restart();
            SendInput(1, ev, inputSize);
            sw.Stop();
            times[n++] = sw.Elapsed.TotalMilliseconds;

            ev[0].u.ki = new KEYBDINPUT { wVk = vk, wScan = 0, dwFlags = 2 };
            sw.Restart();
            SendInput(1, ev, inputSize);
            sw.Stop();
            times[n++] = sw.Elapsed.TotalMilliseconds;
        }
        Pump(300);
        Tap(0x1B); // Escape leaves the cell empty
        Pump(300);
        Array.Sort(times);
        double median = (times[times.Length / 2 - 1] + times[times.Length / 2]) / 2.0;
        double p99 = times[(int)Math.Ceiling(0.99 * times.Length) - 1];
        double max = times[times.Length - 1];
        Console.WriteLine(string.Format(CultureInfo.InvariantCulture,
            "note Excel: time per key event median {0:F2} ms, 99th percentile {1:F2} ms, max {2:F2} ms over {3}",
            median, p99, max, times.Length));
        if (median > 2.0 || max > 100.0)
            Fail(string.Format(CultureInfo.InvariantCulture,
                "Excel: time per key event too slow (median {0:F2} ms, max {1:F2} ms; limits 2 ms and 100 ms)",
                median, max));
    }

    // ---- a Qt 6 normal box and password box, in PySide6 ----

    static string CheckPySide6(string py)
    {
        try
        {
            var p = Process.Start(new ProcessStartInfo(py, "-c \"import PySide6; print(PySide6.__version__)\"")
                { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true });
            var sw = Stopwatch.StartNew();
            while (!p.HasExited && sw.ElapsedMilliseconds < 15000) Pump(20);
            if (!p.HasExited) { KillTree(p); return null; }
            if (p.ExitCode != 0) return null;
            string ver = p.StandardOutput.ReadToEnd().Trim();
            return ver.Length > 0 ? ver : null;
        }
        catch (Exception) { return null; }
    }

    // Reads one string field from a flat JSON object such as {"normal": "hóa", "password": "Password123"}.
    static string JsonField(string json, string key)
    {
        if (string.IsNullOrEmpty(json)) return null;
        string needle = "\"" + key + "\"";
        int i = json.IndexOf(needle, StringComparison.Ordinal);
        if (i < 0) return null;
        i += needle.Length;
        while (i < json.Length && char.IsWhiteSpace(json[i])) i++;
        if (i >= json.Length || json[i] != ':') return null;
        i++;
        while (i < json.Length && char.IsWhiteSpace(json[i])) i++;
        if (i >= json.Length || json[i] != '"') return null;
        i++;
        var sb = new StringBuilder();
        while (i < json.Length)
        {
            char c = json[i++];
            if (c == '"') return sb.ToString();
            if (c != '\\') { sb.Append(c); continue; }
            if (i >= json.Length) return null;
            char e = json[i++];
            if (e == '"' || e == '\\' || e == '/') sb.Append(e);
            else if (e == 'b') sb.Append('\b');
            else if (e == 'f') sb.Append('\f');
            else if (e == 'n') sb.Append('\n');
            else if (e == 'r') sb.Append('\r');
            else if (e == 't') sb.Append('\t');
            else if (e == 'u' && i + 4 <= json.Length)
            {
                sb.Append((char)Convert.ToUInt16(json.Substring(i, 4), 16));
                i += 4;
            }
            else return null;
        }
        return null;
    }

    static void QtPasswordPart()
    {
        string py = Path.GetFullPath(@".venv\Scripts\python.exe");
        if (!File.Exists(py)) { Console.WriteLine("skip qtpassword: {0} not found", py); return; }
        string script = Path.Combine(kit, "qt-password.py");
        if (!File.Exists(script)) { Console.WriteLine("skip qtpassword: {0} not found", script); return; }
        string ver = CheckPySide6(py);
        if (ver == null) { Console.WriteLine("skip qtpassword: PySide6 is not installed in .venv"); return; }
        QtPasswordRun(py, script, ver, 15);
        TakeFocus(stageForm, stageBox);
        QtPasswordRun(py, script, ver, 0);
    }

    static void QtPasswordRun(string py, string script, string ver, int pause)
    {
        string marker = "vietype-real-qtpassword-" + Process.GetCurrentProcess().Id + (pause == 0 ? "-fast" : "-slow");
        string label = "Qt 6" + Speed(pause);
        Process p = null;
        try
        {
            p = Process.Start(new ProcessStartInfo(py, "\"" + script + "\" \"" + marker + "\"")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8
            });
            Task<string> stdoutTask = p.StandardOutput.ReadToEndAsync();
            Task<string> stderrTask = p.StandardError.ReadToEndAsync();
            IntPtr top = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && !p.HasExited && sw.ElapsedMilliseconds < 20000)
            {
                Pump(150);
                top = TopWindowWith(marker);
            }
            if (p.HasExited)
            {
                string err = stderrTask.Wait(2000) ? stderrTask.Result.Trim() : "";
                Fail(label + ": qt-password.py exited early" + (err.Length > 0 ? " (" + err + ")" : ""));
                return;
            }
            if (top == IntPtr.Zero) { Fail(label + ": no window for " + marker + ", so this part did not run"); return; }
            if (!BringToFront(top)) { Fail(label + ": its window did not come to the front, so this part did not run"); return; }
            Pump(800);
            Console.WriteLine("-- Qt 6 password box (PySide6 {0}){1}: window class {2}, focus class {3}", ver, Speed(pause), FrontClass(), FocusClass());
            swallow = false;
            guard = marker;
            keyPause = pause;
            try { TypeKeys("hoas"); }
            finally { keyPause = 15; }
            Pump(300);
            Tap(0x09); // Tab to the password QLineEdit
            Pump(500);
            keyPause = pause;
            try { TypeKeys("Password123"); }
            finally { keyPause = 15; }
            Pump(300);
            guard = null;
            p.StandardInput.WriteLine("done");
            p.StandardInput.Flush();
            sw.Restart();
            while (!p.HasExited && sw.ElapsedMilliseconds < 8000) Pump(50);
            if (!p.HasExited) { Fail(label + ": qt-password.py did not close after done"); return; }
            string output = stdoutTask.Wait(2000) ? stdoutTask.Result.Trim() : "";
            string normal = JsonField(output, "normal");
            string pass = JsonField(output, "password");
            if (normal == null || pass == null)
            {
                Fail(label + ": unexpected output from qt-password.py (\"" + output + "\")");
                return;
            }
            Report(label + " normal box \"hoas\"", normal, "hóa");
            Report(label + " password box \"Password123\"", pass, "Password123");
        }
        catch (Lost ex) { Fail(label + ": " + ex.Message); }
        catch (Exception ex) { Fail(label + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            if (p != null && !p.HasExited) KillTree(p);
            Pump(500);
        }
    }

    // ---- Windows Security prompt (CredUI, roadmap P10) ----

    // On Windows 11, CredUIPromptForWindowsCredentials draws its prompt in CredentialUIBroker.exe,
    // which runs above medium integrity (0x200a on build 26300). Windows keeps a vietype that runs
    // as a normal user from seeing keys typed there, as in an Administrator window: a password
    // reaches the prompt as typed, and Vietnamese does not work in it. A test at medium integrity
    // can neither type into that prompt nor read it, and a window message from here does not
    // close it. So this part checks the two things that decide the result: the prompt's
    // integrity level, and vietype's note that it met a window it cannot type into
    // (AdminNotice). A second process of this program opens the prompt, and ending that process
    // closes it.

    const uint CREDUIWIN_GENERIC = 0x1;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct CREDUI_INFO
    {
        public int cbSize;
        public IntPtr hwndParent;
        public string pszMessageText;
        public string pszCaptionText;
        public IntPtr hbmBanner;
    }

    [DllImport("credui.dll", EntryPoint = "CredUIPromptForWindowsCredentialsW", CharSet = CharSet.Unicode)]
    static extern uint CredUIPromptForWindowsCredentials(ref CREDUI_INFO pUiInfo, uint dwAuthError,
        ref uint pulAuthPackage, IntPtr pvInAuthBuffer, uint ulInAuthBufferSize,
        out IntPtr ppvOutAuthBuffer, out uint pulOutAuthBufferSize, ref bool pfSave, uint dwFlags);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool GetTokenInformation(IntPtr token, int cls, IntPtr buffer, int length, out int needed);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthority(IntPtr sid, uint n);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthorityCount(IntPtr sid);

    // The integrity level of a process (0x2000 is medium, 0x3000 high), or -1 when Windows does
    // not tell.
    static int IntegrityOf(uint pid)
    {
        IntPtr process = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if (process == IntPtr.Zero) return -1;
        IntPtr token = IntPtr.Zero, buffer = Marshal.AllocHGlobal(256);
        try
        {
            int needed;
            if (!OpenProcessToken(process, 0x0008, out token)) return -1; // TOKEN_QUERY
            if (!GetTokenInformation(token, 25, buffer, 256, out needed)) return -1; // TokenIntegrityLevel
            IntPtr sid = Marshal.ReadIntPtr(buffer);
            int count = Marshal.ReadByte(GetSidSubAuthorityCount(sid));
            return Marshal.ReadInt32(GetSidSubAuthority(sid, (uint)(count - 1)));
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
            if (token != IntPtr.Zero) CloseHandle(token);
            CloseHandle(process);
        }
    }

    // real-window-test.exe --credui: opens the prompt and waits. The test ends this process to
    // close the prompt, so nobody types into it. Anything the prompt hands back is zeroed and
    // freed unread.
    static int CredHost()
    {
        var info = new CREDUI_INFO
        {
            cbSize = Marshal.SizeOf(typeof(CREDUI_INFO)),
            pszCaptionText = "vietype-real-credui",
            pszMessageText = "vietype-real-credui"
        };
        uint package = 0;
        bool save = false;
        IntPtr outBuf;
        uint outSize;
        uint rc = CredUIPromptForWindowsCredentials(ref info, 0, ref package, IntPtr.Zero, 0, out outBuf, out outSize, ref save, CREDUIWIN_GENERIC);
        if (outBuf != IntPtr.Zero)
        {
            if (outSize > 0 && outSize <= int.MaxValue) Marshal.Copy(new byte[outSize], 0, outBuf, (int)outSize);
            Marshal.FreeCoTaskMem(outBuf);
        }
        return (int)rc;
    }

    static List<IntPtr> CredUiWindows()
    {
        var list = new List<IntPtr>();
        EnumWindows((h, l) =>
        {
            if (IsWindowVisible(h) && ClassOf(h) == "Credential Dialog Xaml Host") list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list;
    }

    static IntPtr NewCredUiWindow(List<IntPtr> before)
    {
        foreach (IntPtr h in CredUiWindows()) if (!before.Contains(h)) return h;
        return IntPtr.Zero;
    }

    static void CredUiPart()
    {
        const string label = "Windows Security";
        Console.WriteLine("-- the Windows Security prompt (CredUIPromptForWindowsCredentials)");
        // vietype tells the user once per settings about a window it cannot type into, and
        // the elevated part has done that by now. Start it again with no note, as that part does.
        StopV();
        using (RegistryKey k = Registry.CurrentUser.OpenSubKey(SettingsKey.Substring(18), true)) // Software\vietype
            if (k != null) k.DeleteValue("AdminNotice", false);
        StartV();
        while (sinceStart.ElapsedMilliseconds < 12000) Pump(100);
        if (!TakeFocus(stageForm, stageBox)) { Fail(label + ": no focus before the prompt"); return; }
        List<IntPtr> before = CredUiWindows();
        string noteBefore = Note();
        Process host = null;
        try
        {
            host = Process.Start(new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "--credui") { UseShellExecute = false });
            IntPtr top = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 15000 && !host.HasExited)
            {
                Pump(200);
                top = NewCredUiWindow(before);
            }
            if (top == IntPtr.Zero) { Fail(label + ": the prompt did not appear within 15 s"); return; }
            sw.Restart();
            while (GetForegroundWindow() != top && sw.ElapsedMilliseconds < 5000) Pump(100);
            Console.WriteLine("     the prompt is in front: {0}", GetForegroundWindow() == top);
            uint pid;
            GetWindowThreadProcessId(top, out pid);
            int theirs = IntegrityOf(pid), own = IntegrityOf((uint)Process.GetCurrentProcess().Id);
            Console.WriteLine("     the prompt runs in process {0} at integrity 0x{1:x}; this test, like vietype, at 0x{2:x}", pid, theirs, own);
            Report(label + ": the prompt runs above the integrity level of a normal vietype", theirs > own && own > 0 ? "yes" : "no", "yes");
            Pump(2000);
            Report(label + ": vietype's note that it cannot type there", noteBefore + " before, " + Note() + " after", "absent before, there after");
        }
        catch (Exception ex) { Fail(label + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            if (host != null && !host.HasExited) { try { host.Kill(); host.WaitForExit(3000); } catch (Exception) { } }
            var sw = Stopwatch.StartNew();
            while (NewCredUiWindow(before) != IntPtr.Zero && sw.ElapsedMilliseconds < 5000) Pump(200);
            if (NewCredUiWindow(before) != IntPtr.Zero) Fail(label + ": the prompt stayed open after its process ended");
        }
    }

    // ---- terminal windows ----

    // All the text of the control with the focus, for a terminal.
    static string FocusedAllText()
    {
        return OnWorker(() =>
        {
            AutomationElement e = AutomationElement.FocusedElement;
            object p;
            if (e != null && e.TryGetCurrentPattern(TextPattern.Pattern, out p)) return ((TextPattern)p).DocumentRange.GetText(-1);
            return "(the focused element has no text)";
        }, 8000);
    }

    // The shell shows ">" before the line that is typed. This gives the text after the last one.
    static string PromptLine(string all)
    {
        string[] lines = all.Replace("\r", "").Split('\n');
        for (int i = lines.Length - 1; i >= 0; i--)
        {
            string line = lines[i].TrimEnd();
            if (line.StartsWith(">", StringComparison.Ordinal)) return line.Substring(1);
        }
        return "(no line with the prompt)";
    }

    // Types at the prompt of a shell and never presses Enter, so the shell runs nothing.
    static void ConsoleCase(string what, int pause, string keys, string expected)
    {
        Tap(0x1B); // Escape empties the line
        Pump(500);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        string got = null;
        for (int i = 0; i < 8; i++)
        {
            Pump(400);
            string now = PromptLine(FocusedAllText());
            if (now == got) break;
            got = now;
        }
        // A terminal shows no space at the end of a line.
        Report(what + Speed(pause) + " \"" + keys + "\"", got, expected.TrimEnd());
    }

    static void ConsoleWindow(string what, string exe, string args, string name, bool tree)
    {
        IntPtr top = IntPtr.Zero;
        try
        {
            Process.Start(new ProcessStartInfo(exe, args) { UseShellExecute = true });
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 20000) { Pump(300); top = TopWindowWith(name); }
            if (top == IntPtr.Zero) { Console.WriteLine("skip {0}: no window with the title {1}", what, name); return; }
            if (!BringToFront(top)) { Fail(what + ": its window did not come to the front, so this part did not run"); return; }
            Pump(2500);
            swallow = false;
            guard = name;
            stopTree = tree;
            Console.WriteLine("-- {0}: window class {1}, focus class {2}", what, FrontClass(), FocusClass());
            ConsoleCase(what, 15, ShortKeys, ShortText);
            ConsoleCase(what, 0, ShortKeys, ShortText);
            ConsoleCase(what, 0, MixKeys, MixText);
            ConsoleCase(what, 0, "tool<i ko. ", "tôi không. ");
            ConsoleCase(what, 15, "tooi!", "tooi");
            ConsoleCase(what, Stopped, ShortKeys, ShortText);
            ConsoleCase(what, Stopped, "tool<i ko. ", "tôi không. ");
            Tap(0x1B);
            Pump(300);
        }
        catch (Lost ex) { Fail(what + ": " + ex.Message); }
        catch (Exception ex) { Fail(what + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            if (top != IntPtr.Zero) PostMessage(top, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
            Pump(1500);
            if (top != IntPtr.Zero && IsWindowVisible(top)) Console.WriteLine("     the window {0} is still open: close it by hand", name);
        }
    }

    static void TerminalPart()
    {
        string name = "vietype-real-terminal-" + Process.GetCurrentProcess().Id;
        TakeFocus(stageForm, stageBox);
        ConsoleWindow("Windows Terminal, Command Prompt", "wt.exe",
            "-w new nt --title " + name + "-a --suppressApplicationTitle cmd.exe /d /k prompt $G", name + "-a", true);
        TakeFocus(stageForm, stageBox);
        ConsoleWindow("Windows Terminal, PowerShell", "wt.exe",
            "-w new nt --title " + name + "-b --suppressApplicationTitle powershell.exe -NoLogo -NoProfile -NoExit -Command \"function prompt { '>' }\"", name + "-b", true);
        TakeFocus(stageForm, stageBox);
        ConsoleWindow("Classic console window, Command Prompt", "conhost.exe",
            "cmd.exe /d /k \"title " + name + "-c&prompt $G\"", name + "-c", true);
    }

    // The input line of Claude Code, a program drawn with text in the terminal (roadmap P4). Its
    // line starts with ">" after the frame characters, if any.
    static string ClaudeLine(string all)
    {
        string[] lines = all.Replace("\r", "").Split('\n');
        for (int i = lines.Length - 1; i >= 0; i--)
        {
            string line = lines[i].Trim().Trim('\u2502', '|').Trim();
            if (line.StartsWith(">", StringComparison.Ordinal) || line.StartsWith("\u276F", StringComparison.Ordinal))
                return line.Substring(1).TrimEnd('\u00A0', ' ');
        }
        return "(no line with the prompt)";
    }

    // The line of Claude Code's trust question that carries the selection mark.
    static string TrustChoice(string all)
    {
        foreach (string raw in all.Replace("\r", "").Split('\n'))
        {
            string line = raw.Trim();
            if (line.StartsWith("❯", StringComparison.Ordinal)) return line;
        }
        return "(no selection mark)";
    }

    static void ClaudeCase(string what, int pause, string keys, string expected)
    {
        for (int i = 0; i < 40; i++) Tap(0x08); // Backspace empties the line; Escape twice would open a menu
        Pump(600);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        string got = null;
        for (int i = 0; i < 8; i++)
        {
            Pump(400);
            string now = ClaudeLine(FocusedAllText()).Trim();
            if (now == got) break;
            got = now;
        }
        Report(what + Speed(pause) + " \"" + keys + "\"", got, expected.Trim());
    }

    // Claude Code in Windows Terminal, in the empty folder %TEMP%\vietype-claude-part. The first run
    // answers Claude Code's trust question for that folder: Down, and Enter only once the screen
    // shows "Yes" chosen, because Enter on the default choice exits. The prompt never gets
    // Enter, so nothing is sent.
    static void ClaudeCodePart()
    {
        string home = Environment.GetEnvironmentVariable("USERPROFILE") ?? "";
        string exe = Path.Combine(home, @".local\bin\claude.exe");
        if (!File.Exists(exe)) { Console.WriteLine("skip Claude Code: not installed"); return; }
        string name = "vietype-real-claude-" + Process.GetCurrentProcess().Id;
        // A fixed folder, so that it is trusted once, and outside the repository, so that no
        // CLAUDE.md of a parent folder is read.
        string folder = Path.Combine(Path.GetTempPath(), "vietype-claude-part");
        string what = "Claude Code in Windows Terminal";
        IntPtr top = IntPtr.Zero;
        try
        {
            Directory.CreateDirectory(folder);
            Process.Start(new ProcessStartInfo("wt.exe", "-w new nt --title " + name + " --suppressApplicationTitle -d \"" + folder + "\" \"" + exe + "\"") { UseShellExecute = true });
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 20000) { Pump(300); top = TopWindowWith(name); }
            if (top == IntPtr.Zero) { Console.WriteLine("skip {0}: no window with the title {1}", what, name); return; }
            if (!BringToFront(top)) { Fail(what + ": its window did not come to the front, so this part did not run"); return; }
            swallow = false;
            guard = name;
            string screen = "";
            sw.Restart();
            while (sw.ElapsedMilliseconds < 30000)
            {
                Pump(1000);
                screen = FocusedAllText();
                if (screen.IndexOf("trust this folder", StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    // Down moves the choice from "No, exit" to "Yes, I trust this folder". Enter
                    // goes only when the screen shows that choice, once for this fixed folder.
                    Tap(0x28);
                    Pump(1500);
                    string chosen = TrustChoice(FocusedAllText());
                    if (chosen.IndexOf("Yes", StringComparison.Ordinal) < 0) { Console.WriteLine("skip {0}: the trust question did not move to Yes (\"{1}\"), so Enter was not pressed", what, chosen); return; }
                    Tap(0x0D);
                    Pump(5000);
                    continue;
                }
                if (screen.IndexOf("Enter to confirm", StringComparison.Ordinal) >= 0)
                {
                    // Any other question (external CLAUDE.md imports, a new version): Enter only
                    // when the choice in hand is a "No" that goes on, which grants nothing.
                    string chosen = TrustChoice(screen);
                    if (!chosen.StartsWith("❯ No,", StringComparison.Ordinal) || chosen.IndexOf("exit", StringComparison.OrdinalIgnoreCase) >= 0)
                    { Console.WriteLine("skip {0}: Claude Code asks a question the test does not answer (\"{1}\")", what, chosen); return; }
                    Tap(0x0D);
                    Pump(4000);
                    continue;
                }
                if (ClaudeLine(screen) != "(no line with the prompt)") break;
            }
            if (ClaudeLine(screen) == "(no line with the prompt)" || screen.IndexOf("Enter to confirm", StringComparison.Ordinal) >= 0)
            { Fail(what + ": no input line after 30 s, so this part did not run"); return; }
            Console.WriteLine("-- {0}: window class {1}, focus class {2}", what, FrontClass(), FocusClass());
            ClaudeCase(what, 15, ShortKeys, ShortText);
            ClaudeCase(what, 0, ShortKeys, ShortText);
            ClaudeCase(what, 0, MixKeys, MixText);
            ClaudeCase(what, 0, "tool<i ko. ", "tôi không. ");
            ClaudeCase(what, 15, "tooi!", "tooi");
            for (int i = 0; i < 40; i++) Tap(0x08);
        }
        catch (Lost ex) { Fail(what + ": " + ex.Message); }
        catch (Exception ex) { Fail(what + ": " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            if (top != IntPtr.Zero) PostMessage(top, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
            Pump(2000);
            if (top != IntPtr.Zero && IsWindowVisible(top)) Console.WriteLine("     the window {0} is still open: close it by hand", name);
            DeleteFolder(folder);
        }
    }

    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT r);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);

    static void LeftClick(int x, int y)
    {
        CheckGuard();
        SetCursorPos(x, y);
        Pump(150);
        var down = new INPUT { type = 0 };
        down.u.mi = new MOUSEINPUT { dwFlags = 0x0002 }; // MOUSEEVENTF_LEFTDOWN
        var up = new INPUT { type = 0 };
        up.u.mi = new MOUSEINPUT { dwFlags = 0x0004 };   // MOUSEEVENTF_LEFTUP
        SendInput(2, new[] { down, up }, Marshal.SizeOf(typeof(INPUT)));
        Pump(400);
    }

    // Adobe Photoshop's type tool, which draws its own text and takes keys through its own
    // input code (roadmap P5). The test starts Photoshop through its automation interface,
    // makes a new document that is never saved, clicks on the canvas with the type tool and
    // reads the text layer back after Ctrl+Enter. It skips when Photoshop already runs, so it
    // never touches the user's documents, and it quits the Photoshop it started.
    static void PhotoshopPart()
    {
        Type type = Type.GetTypeFromProgID("Photoshop.Application");
        if (type == null) { Console.WriteLine("skip Photoshop: not installed"); return; }
        if (Process.GetProcessesByName("Photoshop").Length > 0) { Console.WriteLine("skip Photoshop: it runs already, and the test does not touch the user's documents"); return; }
        string name = "vietype-real-ps-" + Process.GetCurrentProcess().Id;
        dynamic ps = null, doc = null;
        object units = null;
        IntPtr top = IntPtr.Zero;
        try
        {
            // Started as a program, not through automation: Photoshop 28 often did not answer an
            // automation start in time, and it crashed when automation told it to quit.
            string exe = null;
            foreach (string dir in Directory.GetDirectories(Environment.GetEnvironmentVariable("ProgramFiles") + @"\Adobe", "Adobe Photoshop *"))
                if (File.Exists(Path.Combine(dir, "Photoshop.exe")) && (exe == null || string.CompareOrdinal(dir, exe) > 0)) exe = Path.Combine(dir, "Photoshop.exe");
            if (exe == null) { Console.WriteLine("skip Photoshop: Photoshop.exe not found"); return; }
            Process.Start(exe);
            var start = Stopwatch.StartNew();
            while (ps == null && start.ElapsedMilliseconds < 180000)
            {
                Pump(2000);
                try { ps = Marshal.GetActiveObject("Photoshop.Application"); } catch (COMException) { }
            }
            if (ps == null) { Fail("Photoshop: it did not answer in 3 minutes, so this part did not run"); return; }
            ps.DisplayDialogs = 3; // no dialogs
            units = ps.Preferences.RulerUnits;
            ps.Preferences.RulerUnits = 1; // pixels
            doc = ps.Documents.Add(1600, 900, 72, name);
            ps.DoJavaScript("app.runMenuItem(stringIDToTypeID('fitOnScreen'))");
            ps.CurrentTool = "typeCreateOrEditTool";
            var sw = Stopwatch.StartNew();
            while (top == IntPtr.Zero && sw.ElapsedMilliseconds < 30000)
            {
                Pump(500);
                foreach (Process p in Process.GetProcessesByName("Photoshop")) if (p.MainWindowHandle != IntPtr.Zero) top = p.MainWindowHandle;
            }
            if (top == IntPtr.Zero) { Fail("Photoshop: no main window, so this part did not run"); return; }
            if (!BringToFront(top)) { Fail("Photoshop: its window did not come to the front, so this part did not run"); return; }
            Pump(2000);
            string title = FrontTitle();
            Console.WriteLine("-- Photoshop {0}: window class {1}, title \"{2}\"", (string)ps.Version, FrontClass(), title);
            if (title.Length == 0) { Fail("Photoshop: its window has no title, so the test cannot keep its keys to it"); return; }
            RECT r;
            GetWindowRect(top, out r);
            swallow = false;
            guard = title;
            int x = (r.Left + r.Right) / 2, y = (r.Top + r.Bottom) / 2;
            PhotoshopCase(ps, doc, x, y, 15, FastKeys, FastText);
            PhotoshopCase(ps, doc, x, y, 0, FastKeys, FastText);
            PhotoshopCase(ps, doc, x, y, 0, MixKeys, MixText);
            PhotoshopCase(ps, doc, x, y, 0, "tool<i ko. ", "tôi không. ");
            PhotoshopCase(ps, doc, x, y, 15, "tooi!", "tooi");
        }
        catch (Lost ex) { Fail("Photoshop: " + ex.Message); }
        catch (Exception ex) { Fail("Photoshop: " + ex.GetType().Name + ": " + ex.Message); }
        finally
        {
            keyPause = 15;
            guard = null;
            swallow = true;
            ReleaseModifiers();
            try { if (units != null) ps.Preferences.RulerUnits = units; } catch (Exception) { }
            try { if (doc != null) doc.Close(2); } catch (Exception) { } // 2: do not save
            Pump(1000);
            if (top != IntPtr.Zero) PostMessage(top, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
            Pump(8000);
            if (Process.GetProcessesByName("Photoshop").Length > 0) Console.WriteLine("     Photoshop is still open: close it by hand");
        }
    }

    // One click with the type tool makes a new text layer and puts the cursor in it. Ctrl+Enter
    // ends the edit; the layer is read and then deleted, so the next click makes a new one.
    static void PhotoshopCase(dynamic ps, dynamic doc, int x, int y, int pause, string keys, string expected)
    {
        int before = (int)doc.ArtLayers.Count;
        LeftClick(x, y);
        Pump(800);
        keyPause = pause;
        try { TypeKeys(keys); }
        finally { keyPause = 15; }
        Pump(1500);
        Chord(0x0D); // Ctrl+Enter commits the text
        Pump(1500);
        string got;
        try
        {
            if ((int)doc.ArtLayers.Count == before) got = "(no new text layer)";
            else
            {
                dynamic layer = doc.ActiveLayer;
                got = ((string)layer.TextItem.Contents).Replace('\r', '|');
                layer.Delete();
            }
        }
        catch (Exception ex) { got = "(" + ex.GetType().Name + ")"; }
        Report("Photoshop" + Speed(pause) + " \"" + keys + "\"", got, expected);
    }

    static Form stageForm;
    static Control stageBox;

    [STAThread]
    static int Main(string[] args)
    {
        if (args.Length > 0 && args[0] == "--boxes") return BoxHost();
        if (args.Length > 0 && args[0] == "--wpf") return WpfHost();
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length >= 3 && args[0] == "--admin-box") return AdminBox(args[1], args[2]);
        if (args.Length >= 1 && args[0] == "--edit-box") return EditBox();
        if (args.Length >= 1 && args[0] == "--credui") return CredHost();
        if (args.Length >= 1 && args[0] == "--front-box") return FrontBox();
        if (args.Length < 1) { Console.WriteLine("usage: real-window-test.exe <vietype.exe> [--now]"); return 2; }
        if (Process.GetProcessesByName("vietype").Length > 0) { Console.WriteLine("Stop vietype first. tests\\live.ps1 stops it and starts it again afterwards."); return 2; }
        vietypeExe = Path.GetFullPath(args[0]);
        // The page and the browser settings are in tests\real-window of the repository that the
        // tested vietype.exe was built in. The downloaded programs are outside git.
        kit = Path.GetFullPath(Path.Combine(Path.GetDirectoryName(vietypeExe), @"..\tests\real-window"));
        if (!Directory.Exists(kit)) kit = Path.GetFullPath(@"tests\real-window");
        if (!File.Exists(Path.Combine(kit, "page.html"))) { Console.WriteLine("tests\\real-window\\page.html not found. Not run."); return 2; }
        dl = Environment.GetEnvironmentVariable("VIETYPE_TEST_PROGRAMS");
        if (string.IsNullOrEmpty(dl)) dl = Path.GetFullPath(Path.Combine(kit, @"..\..\scratch\real-window-programs"));
        string wanted = Environment.GetEnvironmentVariable("VIETYPE_PARTS");
        if (string.IsNullOrEmpty(wanted)) wanted = "winforms,notepad,explorer,boxes,wpf,qt,qtpassword,pages,rich,webview,vscode,word,excel,photoshop,terminal,claude,firefox,coccoc,keepass,elevated,addressbar,credui";
        var parts = new List<string>(wanted.Split(','));
        layoutCases = parts.Contains("layouts");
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
        try
        {
            StartV();
            string page = Path.Combine(kit, "page.html");
            string url = new Uri(page).AbsoluteUri;
            using (var form = new Form { Text = "vietype real-window test", Width = 320, Height = 100, TopMost = true, ShowInTaskbar = false })
            {
                var normal = new TextBox { Left = 10, Top = 10, Width = 280 };
                form.Controls.Add(normal);
                form.Show();
                Pump(300);
                if (!TakeFocus(form, normal)) { Console.WriteLine("FAIL Windows did not give the test window the focus. Not run."); return 1; }
                Case("tooi ", "tôi ");

                if (parts.Contains("winforms"))
                {
                    TakeFocus(form, normal);
                    string self = Process.GetCurrentProcess().MainModule.FileName;
                    PagePart("Win32 edit boxes", () => Process.Start(new ProcessStartInfo(self, "--edit-box") { UseShellExecute = false }), null, true);
                }

                if (parts.Contains("notepad")) { TakeFocus(form, normal); NotepadPart(); }

                if (parts.Contains("pages"))
                    foreach (string which in new[] { "Edge", "Chrome" })
                    {
                        TakeFocus(form, normal);
                        string profile = Path.Combine(Path.GetTempPath(), "vietype-real-" + which.ToLowerInvariant());
                        string w = which;
                        PagePart(which, () => StartChromiumApp(w, profile, url), () => DeleteFolder(profile));
                    }

                if (parts.Contains("explorer")) { TakeFocus(form, normal); ExplorerPart(); }

                if (parts.Contains("rich"))
                {
                    string rich = new Uri(Path.Combine(kit, "rich.html")).AbsoluteUri;
                    foreach (string which in new[] { "Edge", "Chrome" })
                    {
                        TakeFocus(form, normal);
                        string profile = Path.Combine(Path.GetTempPath(), "vietype-real-rich-" + which.ToLowerInvariant());
                        string w = which;
                        RichPart(which, () => StartChromiumApp(w, profile, rich), () => DeleteFolder(profile));
                    }
                    string richHost = Path.Combine(dl, @"webview2\host\webhost.exe");
                    string richData = Path.Combine(Path.GetTempPath(), "vietype-real-rich-webview");
                    if (File.Exists(richHost))
                    {
                        TakeFocus(form, normal);
                        RichPart("WebView2", () => Process.Start(new ProcessStartInfo(richHost, "\"" + rich + "\" \"" + richData + "\"") { UseShellExecute = false }),
                            () => DeleteFolder(richData));
                    }
                }

                stageForm = form;
                stageBox = normal;
                if (parts.Contains("boxes"))
                {
                    TakeFocus(form, normal);
                    TwoBoxPart("boxes", "--boxes", "vietype-box|", "r", "Rich text box of Windows", "e", "Plain box with several lines");
                }
                if (parts.Contains("wpf"))
                {
                    TakeFocus(form, normal);
                    TwoBoxPart("wpf", "--wpf", "vietype-wpf|", "e", "WPF text box", "r", "WPF rich text box");
                }
                if (parts.Contains("qt")) { TakeFocus(form, normal); QtPart(); }
                if (parts.Contains("qtpassword")) { TakeFocus(form, normal); QtPasswordPart(); }
                if (parts.Contains("excel")) { TakeFocus(form, normal); ExcelPart(); }
                if (parts.Contains("photoshop")) { TakeFocus(form, normal); PhotoshopPart(); }
                if (parts.Contains("terminal")) { TerminalPart(); TakeFocus(form, normal); }
                if (parts.Contains("claude")) { TakeFocus(form, normal); ClaudeCodePart(); TakeFocus(form, normal); }
                if (parts.Contains("editors")) { EditorsPart(); TakeFocus(form, normal); }
                if (parts.Contains("vscode")) { TakeFocus(form, normal); VsCodePart(false); TakeFocus(form, normal); VsCodePart(true); }
                if (parts.Contains("word")) { TakeFocus(form, normal); WordPart(); }

                if (parts.Contains("webview"))
                {
                    TakeFocus(form, normal);
                    string host = Path.Combine(dl, @"webview2\host\webhost.exe");
                    string data = Path.Combine(Path.GetTempPath(), "vietype-real-webview");
                    if (!File.Exists(host)) Console.WriteLine("skip WebView2: {0} not built", host);
                    else PagePart("WebView2 in a WinForms window",
                        () => Process.Start(new ProcessStartInfo(host, "\"" + url + "\" \"" + data + "\"") { UseShellExecute = false }),
                        () => DeleteFolder(data));
                }

                if (parts.Contains("firefox"))
                {
                    TakeFocus(form, normal);
                    string core = Path.Combine(dl, @"firefox\app\core");
                    string fx = Path.Combine(core, "firefox.exe");
                    string profile = Path.Combine(Path.GetTempPath(), "vietype-real-firefox");
                    Func<string, Process> startFirefox = address =>
                    {
                        DeleteFolder(profile);
                        Directory.CreateDirectory(profile);
                        File.Copy(Path.Combine(kit, "firefox-user.js"), Path.Combine(profile, "user.js"), true);
                        // The policies turn off updates, telemetry and the first-run pages.
                        string policies = Path.Combine(core, "distribution");
                        Directory.CreateDirectory(policies);
                        File.Copy(Path.Combine(kit, "firefox-policies.json"), Path.Combine(policies, "policies.json"), true);
                        return Process.Start(new ProcessStartInfo(fx,
                            "-no-remote -new-instance -profile \"" + profile + "\" -width 760 -height 620 \"" + address + "\"") { UseShellExecute = false });
                    };
                    Action stopFirefox = () => { KillByFolder("firefox", core); Pump(1500); DeleteFolder(profile); };
                    if (!File.Exists(fx)) Console.WriteLine("skip Firefox: {0} not unpacked", fx);
                    else
                    {
                        PagePart("Firefox", () => startFirefox(url), stopFirefox);
                        TakeFocus(form, normal);
                        RichPart("Firefox", () => startFirefox(new Uri(Path.Combine(kit, "rich.html")).AbsoluteUri), stopFirefox);
                    }
                }

                if (parts.Contains("coccoc"))
                {
                    TakeFocus(form, normal);
                    string profile = Path.Combine(Path.GetTempPath(), "vietype-real-coccoc");
                    PagePart("CocCoc", () => StartChromiumApp("CocCoc", profile, url), () => DeleteFolder(profile));
                    AddressBarPart("CocCoc", form, normal);
                }

                if (parts.Contains("keepass")) { TakeFocus(form, normal); KeePassPart(url); }
                if (parts.Contains("elevated")) ElevatedPart(form, normal);
                if (parts.Contains("addressbar"))
                    foreach (string which in new[] { "Chrome", "Edge" })
                        AddressBarPart(which, form, normal);
                if (parts.Contains("credui")) CredUiPart(); // last: it starts vietype again

                if (TakeFocus(form, normal)) Case("tooi ", "tôi ");
                form.Close();
            }
            Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
        }
        finally
        {
            UnhookWindowsHookEx(hook);
            ReleaseModifiers();
            if (v != null && !v.HasExited) v.Kill();
            if (server != null) server.Stop();
        }
        return failures == 0 ? 0 : 1;
    }
}
