// Watches key presses with a low-level keyboard hook and passes them to Composer, which
// decides how the current word changes. Only the current word, the last word and a running
// English/Vietnamese score are kept, in memory. They are dropped at every mouse click,
// arrow key, shortcut or window change. Nothing is written to disk and nothing is sent anywhere.
// Keys typed into a password box go through untouched and are not kept at all. A Win32
// password box is known by its window style. For browsers and other programs that draw
// their own controls, PasswordWatch asks Windows whether the focused field is a password.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security;
using System.Text;
using System.Threading;

namespace Vietype
{
    sealed class KeyboardHook : IDisposable
    {
        public bool Enabled = true;
        public bool Paused;                    // true while the shortcut editor's key column has the focus
        public bool FlipKeyEnabled = true;     // tap Shift twice to flip the last word
        public bool PasswordCheck = true;      // ask UI Automation about password fields in browsers
        public readonly Composer Composer = new Composer();
        public event Action ToggleRequested;

        public InputMethod Method { get { return Composer.Method; } set { Composer.Method = value; } }
        public bool NewStyle { get { return Composer.NewStyle; } set { Composer.NewStyle = value; } }
        public bool AutoDetect { get { return Composer.AutoDetect; } set { Composer.AutoDetect = value; } }
        public bool ShortcutsEnabled { get { return Composer.ShortcutsEnabled; } set { Composer.ShortcutsEnabled = value; } }

        // Marks the keys this app sends, so the hook skips them.
        static readonly IntPtr OwnTag = new IntPtr(0x56545950);
        static readonly int GuiThreadInfoSize = Marshal.SizeOf(typeof(Native.GUITHREADINFO));
        static readonly int InputSize = Marshal.SizeOf(typeof(Native.INPUT));
        const ushort Filler = 0x202F; // narrow no-break space, never part of a suggestion
        const uint DoubleTapMs = 400;

        readonly Native.HookProc keyProc, mouseProc; // kept as fields so the GC never collects them
        IntPtr keyHook, mouseHook;
        IntPtr lastWindow;
        readonly PasswordWatch watch = new PasswordWatch();
        IntPtr lastFocus, lastFocusTop;        // the control and window that focusIsEdit and focusDrawsOwn describe
        IntPtr lastControl;                    // the last control of that window that had the focus
        bool focusIsEdit, focusDrawsOwn;
        bool focusAdobe;                       // the window gets edits with no filler and separated Backspaces (Features.SeparatesBackspaces)
        bool focusByMessage;                   // that control takes its text as window messages (Features.TakesMessages)
        uint focusThread;                      // the thread that owns that window, for its keyboard layout
        int focusLimit;                        // the length limit of that control when it is a Win32 edit box with a small one, else 0
        bool ctrlDown, shiftDown, comboArmed, comboDirty;
        bool shiftTapClean;
        uint lastShiftTap;
        Native.INPUT[] inputBuf = new Native.INPUT[64];
        readonly byte[] keyState = new byte[256];
        readonly char[] keyChars = new char[8];
        bool deadKey;                          // the last key went to a control that takes messages as a real dead key
        bool modifierSeen;                     // Ctrl or Alt was used, and the control that takes messages has not shown since that it keeps up
        long modifierAt;                       // when the last Ctrl or Alt key event came, in Stopwatch ticks
        bool waitedOut;                        // that control did not answer in time for the key in hand
        StringBuilder clsBuf = new StringBuilder(128);
        int lastKeyTick, lastMouseTick;        // when Windows last called each hook, as Environment.TickCount
        readonly HookWatch check = new HookWatch();
        public int Reinstalls;                 // how often Check put the hooks in again
        public int Removed;                    // how often Windows no longer knew an old hook then
        public bool Broken;                    // Windows refused a new keyboard hook; Check tries again
        volatile bool closed;                  // Unhook ran: no hook goes in from now on
        IntPtr errorWindow;                    // the app's window, to post WM_APP_ERROR on a hook error
        uint errorMessage;
        Exception hookError;                   // the first error inside a hook callback, reported once
        public Exception HookError { get { return hookError; } }

        public void ReportErrorsTo(IntPtr window, uint message)
        {
            errorWindow = window;
            errorMessage = message;
        }

        // Only called on the catch branch of OnKey and OnMouse. Keeps the first error of a
        // run in one field and posts WM_APP_ERROR once, so the report is written on the
        // window procedure and never inside Windows' input path.
        void NoteHookError(Exception ex)
        {
            if (hookError != null) return;
            hookError = ex;
            if (errorWindow != IntPtr.Zero)
                Native.PostMessage(errorWindow, errorMessage, IntPtr.Zero, new IntPtr(1));
        }

        public KeyboardHook()
        {
            Composer.Shortcuts = Features.DefaultShortcuts();
            keyProc = OnKey;
            mouseProc = OnMouse;
        }

        // The app calls this as the last step of its start. Windows removes a low-level hook,
        // without a word, when its thread does not answer in time, and until v0.4.1 the hook
        // was in place while that thread still read settings and files.
        public void Install()
        {
            if (keyHook != IntPtr.Zero) return;
            IntPtr mod = Native.GetModuleHandle(null);
            keyHook = Native.SetWindowsHookEx(Native.WH_KEYBOARD_LL, keyProc, mod, 0);
            mouseHook = Native.SetWindowsHookEx(Native.WH_MOUSE_LL, mouseProc, mod, 0);
            if (keyHook == IntPtr.Zero)
                throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            int now = Environment.TickCount;
            lastKeyTick = lastMouseTick = now;
            check.Started(now);
        }

        // Windows removes a low-level hook, without a word, at the eleventh call that this
        // thread answers late (measured on Windows 11 build 26300: 300 ms for the first late
        // answer, about 30 ms for each one after it, counted over the life of the hook). The
        // app's timer calls this once a second on the thread that owns the hooks. HookWatch
        // decides from three times: the last input Windows saw, and the last call to each
        // hook. Returns the reason when the hooks went in again, else HookWatch.None.
        public int Check()
        {
            if (closed || keyHook == IntPtr.Zero) return HookWatch.None;
            int now = Environment.TickCount;
            int seen = unchecked(lastKeyTick - lastMouseTick) > 0 ? lastKeyTick : lastMouseTick;
            var info = new Native.LASTINPUTINFO();
            info.cbSize = 8;
            int input = Native.GetLastInputInfo(ref info) ? unchecked((int)info.dwTime) : seen;
            int why = check.Tick(now, input, lastKeyTick, lastMouseTick);
            if (why == HookWatch.None && Broken) why = HookWatch.Unseen;
            if (why != HookWatch.None) Reinstall(now, why, unchecked(input - seen) > 0);
            return why;
        }

        // New hooks in, then the old ones out, with no message handled in between, so that
        // no key is handled twice. A key that is on its way to the old hook in that moment,
        // about 1.5 microseconds, reaches no hook: in the prototype 94 of 20,000 keys did,
        // with a reinstall every 300 microseconds. With the old hook out first it was 5,376.
        // UnhookWindowsHookEx fails for a hook that Windows removed, which is
        // how the app knows. unseen: Windows saw input after the last call to a hook, so keys
        // may have passed without the word logic, and the word it holds is not on the screen.
        // HookWatch.Forget says when the word goes.
        void Reinstall(int now, int why, bool unseen)
        {
            IntPtr mod = Native.GetModuleHandle(null);
            bool gone = false;
            IntPtr key = Native.SetWindowsHookEx(Native.WH_KEYBOARD_LL, keyProc, mod, 0);
            if (key != IntPtr.Zero)
            {
                if (!Native.UnhookWindowsHookEx(keyHook)) gone = true;
                keyHook = key;
                Broken = false;
            }
            else if (why != HookWatch.Refresh) Broken = true;
            IntPtr mouse = Native.SetWindowsHookEx(Native.WH_MOUSE_LL, mouseProc, mod, 0);
            if (mouse != IntPtr.Zero)
            {
                if (mouseHook != IntPtr.Zero && !Native.UnhookWindowsHookEx(mouseHook)) gone = true;
                mouseHook = mouse;
            }
            if (key == IntPtr.Zero) return; // the old hook stays, and the next tick tries again
            lastKeyTick = lastMouseTick = now;
            check.Installed(now, why, gone);
            Reinstalls++;
            if (gone) Removed++;
            if (HookWatch.Forget(why, gone, unseen))
            {
                // What the hook knows may be old: the word, and which modifier keys are down.
                Reset();
                ctrlDown = shiftDown = comboArmed = comboDirty = shiftTapClean = false;
                deadKey = false;
                modifierSeen = true;
                modifierAt = Stopwatch.GetTimestamp();
            }
            // Another thread took the hooks out for good while this ran (Crash.Fatal).
            if (closed) Unhook();
        }

        public void SetShortcuts(Dictionary<string, string> map)
        {
            Composer.Shortcuts = map ?? new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        }

        // Forgets the word. Whatever calls this (a click, an arrow key, a shortcut, a window
        // change) may also have moved the focus, so the password answer is asked again.
        public void Reset()
        {
            ClearWord();
            watch.FocusMoved();
        }

        void ClearWord()
        {
            Composer.Reset();
            lastShiftTap = 0;
        }

        IntPtr OnMouse(int code, IntPtr wParam, IntPtr lParam)
        {
            lastMouseTick = Environment.TickCount; // for Check; nothing else is new on this path
            if (code >= 0)
            {
                int msg = wParam.ToInt32();
                if (msg == Native.WM_LBUTTONDOWN || msg == Native.WM_RBUTTONDOWN ||
                    msg == Native.WM_MBUTTONDOWN || msg == Native.WM_XBUTTONDOWN)
                {
                    try { Reset(); }
                    catch (Exception ex) { NoteHookError(ex); } // an error must not reach Windows' input path
                }
            }
            return Native.CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        }

        static Native.KBDLLHOOKSTRUCT ReadHookStruct(IntPtr lParam)
        {
            return new Native.KBDLLHOOKSTRUCT
            {
                vkCode = (uint)Marshal.ReadInt32(lParam, 0),
                scanCode = (uint)Marshal.ReadInt32(lParam, 4),
                flags = (uint)Marshal.ReadInt32(lParam, 8),
                time = (uint)Marshal.ReadInt32(lParam, 12),
                dwExtraInfo = Marshal.ReadIntPtr(lParam, 16)
            };
        }

        IntPtr OnKey(int code, IntPtr wParam, IntPtr lParam)
        {
            lastKeyTick = Environment.TickCount; // for Check; nothing else is new on this path
            if (code < 0) return Native.CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            if (Marshal.ReadIntPtr(lParam, 16) == OwnTag) return Native.CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
            Native.KBDLLHOOKSTRUCT k = ReadHookStruct(lParam);
            bool swallow;
            try
            {
                swallow = Handle(wParam.ToInt32(), k);
            }
            catch (Exception ex)
            {
                // An error here must never eat a key or reach Windows' input path.
                NoteHookError(ex);
                try { Reset(); }
                catch (Exception) { }
                swallow = false;
            }
            if (swallow) return new IntPtr(1);
            return Native.CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        }

        // Returns true when the key was replaced and must not reach the app.
        bool Handle(int msg, Native.KBDLLHOOKSTRUCT k)
        {
            uint vk = k.vkCode;
            bool down = msg == Native.WM_KEYDOWN || msg == Native.WM_SYSKEYDOWN;
            bool isCtrl = vk == 0x11 || vk == 0xA2 || vk == 0xA3;
            bool isShift = vk == 0x10 || vk == 0xA0 || vk == 0xA1;
            if (isCtrl || vk == 0x12 || vk == 0xA4 || vk == 0xA5) // Ctrl or Alt, pressed or let go
            {
                modifierSeen = true;
                modifierAt = Stopwatch.GetTimestamp();
            }
            waitedOut = false;

            // Ctrl+Shift pressed and released with no other key toggles Vietnamese.
            // Shift tapped twice on its own flips the last word.
            if (isCtrl || isShift)
            {
                // Alt+Shift and Win+Ctrl+Shift belong to Windows. They never toggle or flip.
                bool otherMod = Pressed(0x12) || Pressed(0x5B) || Pressed(0x5C);
                if (otherMod)
                {
                    comboDirty = true;
                    comboArmed = false;
                    shiftTapClean = false;
                    lastShiftTap = 0;
                }
                if (down)
                {
                    // Re-read the other modifier, in case its key-up went to a window this hook cannot see.
                    bool wasShift = shiftDown;
                    if (isCtrl) { ctrlDown = true; shiftDown = Pressed(0x10); }
                    else { shiftDown = true; ctrlDown = Pressed(0x11); }
                    if (ctrlDown && shiftDown && !comboDirty) comboArmed = true;
                    if (isShift && !wasShift) shiftTapClean = !ctrlDown && !otherMod; // ignore key repeat
                    if (isCtrl) shiftTapClean = false;
                }
                else
                {
                    if (comboArmed && !comboDirty)
                    {
                        comboArmed = false;
                        comboDirty = true;
                        Reset();
                        var h = ToggleRequested;
                        if (h != null) h();
                    }
                    if (isShift && shiftTapClean)
                    {
                        shiftTapClean = false;
                        if (lastShiftTap != 0 && k.time - lastShiftTap <= DoubleTapMs)
                        {
                            lastShiftTap = 0;
                            if (Enabled && !Paused && FlipKeyEnabled)
                            {
                                // The window may have changed with no key or click in between.
                                IntPtr now = Native.GetForegroundWindow();
                                if (now != lastWindow) { Reset(); lastWindow = now; }
                                // The focus may sit in a password field by now. A flip there
                                // would type the last word into it.
                                int kind = FocusKind(now);
                                if (kind == Win32Password ||
                                    (kind == DrawsOwnControls && PasswordCheck && watch.IsPassword()))
                                    ClearWord();
                                else if (focusByMessage && lastFocus != IntPtr.Zero)
                                    PostEdit(Deliverable(Composer.Flip()));
                                else
                                    SendToBox(Composer.Flip(), null);
                            }
                        }
                        else
                        {
                            lastShiftTap = k.time;
                        }
                    }
                    if (isCtrl) ctrlDown = false; else shiftDown = false;
                    if (!ctrlDown && !shiftDown) { comboArmed = false; comboDirty = false; }
                }
                return false;
            }
            if (!down) return false;
            if (ctrlDown || shiftDown) { comboDirty = true; comboArmed = false; }
            shiftTapClean = false;
            lastShiftTap = 0;

            // Lock keys, Alt and Windows keys on their own leave the word alone.
            if (vk == 0x14 || vk == 0x90 || vk == 0x91 || vk == 0x12 || vk == 0xA4 || vk == 0xA5 ||
                vk == 0x5B || vk == 0x5C)
                return false;

            if (!Enabled || Paused) return false;

            IntPtr fg = Native.GetForegroundWindow();
            if (fg != lastWindow) { Reset(); lastWindow = fg; }

            int focus = FocusKind(fg);
            if (focus == Win32Password)
            {
                ClearWord(); // a password is typed exactly as the keys say, and none of it is kept
                return false;
            }

            // Windows 11 Notepad gets every character and every edit as a window message,
            // because it can handle keys out of order (Features.TakesMessages).
            bool byMessage = focusByMessage && lastFocus != IntPtr.Zero;

            // The key after a dead key. On a US-International keyboard "'" and then "e" type
            // "é". Notepad joins the two only when both reach it as real keys, so this key
            // goes as it is. The word logic does not know what the two keys typed.
            if (deadKey)
            {
                deadKey = false;
                if (byMessage)
                {
                    ClearWord();
                    return false;
                }
            }

            if (msg == Native.WM_SYSKEYDOWN || Pressed(0x11) || Pressed(0x12) || Pressed(0x5B) || Pressed(0x5C))
            {
                Reset(); // a shortcut such as Ctrl+C
                // AltGr is Ctrl with Alt. A character it types goes as a message, as letters
                // do. With a key it can also be a dead key ("~" on a French keyboard).
                return byMessage && PostAltGr(vk, k.scanCode, Pressed(0x10), Pressed(0x11), Pressed(0x12),
                    Pressed(0x5B) || Pressed(0x5C), Native.GetKeyboardLayout(focusThread));
            }

            // Ctrl or Alt was used. The first key after it asks whether the window keeps up.
            if (byMessage && modifierSeen) Settled(false);

            bool shift = Pressed(0x10);
            char ch = MapKey(vk, shift);
            bool movesFocus = vk == 0x09 || vk == 0x0D; // Tab and Enter: the next key may be in another field

            // Only keys that would change the word are worth a question to the other program.
            if (focus == DrawsOwnControls && PasswordCheck
                && Features.AsksAboutPassword(vk, ch, shift, Composer.WordLength)
                && watch.IsPassword())
            {
                ClearWord();
                if (movesFocus) watch.FocusMoved();
                return false;
            }

            if (vk == 0x08) // Backspace
            {
                Edit e = Composer.Backspace();
                if (byMessage)
                {
                    e = Deliverable(e);
                    return e == null ? PostTyped(vk, k.scanCode, shift) : PostEdit(e);
                }
                if (e == null) return false;
                return SendToBox(e, null);
            }

            if (ch != '\0')
            {
                Edit e = Composer.Letter(ch);
                // A plain letter or digit goes as the character that this key types on the
                // user's keyboard layout, as the real key would: on a French keyboard the
                // digit row types "&" and "é", not "1" and "2".
                if (byMessage)
                {
                    e = Deliverable(e);
                    return e == null ? PostTyped(vk, k.scanCode, shift) : PostEdit(e);
                }
                if (e == null)
                {
                    // A plain letter goes through as the real key. A full box drops it, so
                    // the word on the screen is no longer the word the Composer holds.
                    if (BoxIsFull()) ClearWord();
                    return false;
                }
                return SendToBox(e, null);
            }

            if (Features.IsWordEndKey(vk, shift))
            {
                char sep = vk == 0x20 ? ' ' : vk == 0x0D ? '\n' : vk == 0x09 ? '\t'
                    : Features.IsSentenceMark(vk, shift) ? '.' : vk == 0xDE && !shift ? '\'' : '#';
                Edit e = Composer.WordEnd(sep);
                if (movesFocus) watch.FocusMoved();
                if (byMessage)
                {
                    // The edit, then the ending key. A key that cannot go as a message goes
                    // as the real key, which Notepad takes after the messages.
                    e = Deliverable(e);
                    if (e != null)
                    {
                        if (!PostEdit(e)) return false;
                        if (!focusByMessage) return true; // the window refused a part of the edit
                    }
                    return PostTyped(vk, k.scanCode, shift);
                }
                if (e == null)
                {
                    // A full box drops the ending key. The Composer counts on that key when
                    // Shift is tapped twice, so the word is forgotten.
                    if (BoxIsFull()) ClearWord();
                    return false;
                }
                return SendToBox(e, k); // the edit, then the ending key again
            }

            Reset(); // arrows, Home, Delete and other keys move the cursor or change the text
            // A key that types a character here (a key of another keyboard layout) goes as a
            // message too. As a real key it could land after a letter typed later.
            return byMessage && PostTyped(vk, k.scanCode, shift);
        }

        static bool Pressed(int vk)
        {
            return (Native.GetAsyncKeyState(vk) & 0x8000) != 0;
        }

        const int NormalControl = 0, Win32Password = 1, DrawsOwnControls = 2;

        // Says what kind of control has the keyboard focus.
        // Win32Password: a Win32 edit box in password mode (the ES_PASSWORD style).
        // DrawsOwnControls: a browser or another program whose fields are not Win32 controls,
        // so only UI Automation can say whether the focused one is a password field.
        // Reads the control's style and class name, never its text. The class names are read
        // again only when the focused control or the window changes.
        int FocusKind(IntPtr foreground)
        {
            if (foreground == IntPtr.Zero) return NoFocus(foreground);
            uint pid;
            uint thread = Native.GetWindowThreadProcessId(foreground, out pid);
            if (thread == 0) return NoFocus(foreground);
            var info = new Native.GUITHREADINFO();
            info.cbSize = GuiThreadInfoSize;
            IntPtr focus = Native.GetGUIThreadInfo(thread, ref info) ? info.hwndFocus : IntPtr.Zero;
            if (focus != lastFocus || foreground != lastFocusTop)
            {
                // Another control of the same window has the focus, with no click and no key
                // that this hook saw (a form that jumps to its next box). The word on screen
                // is in the old control. A focus that Windows did not report (zero) is no jump.
                bool sameWindow = foreground == lastFocusTop;
                bool otherControl = sameWindow && focus != IntPtr.Zero && lastControl != IntPtr.Zero && focus != lastControl;
                if (!sameWindow || focus != IntPtr.Zero) lastControl = focus;
                if (otherControl) ClearWord();
                lastFocus = focus;
                lastFocusTop = foreground;
                string cls = focus == IntPtr.Zero ? "" : ClassName(focus);
                focusIsEdit = cls.IndexOf("edit", StringComparison.OrdinalIgnoreCase) >= 0;
                focusByMessage = focus != IntPtr.Zero && Features.TakesMessages(cls);
                // A control that takes messages is asked for nothing, also not for its limit.
                focusLimit = focusIsEdit && !focusByMessage ? EditLimit(focus) : 0;
                focusThread = thread;
                string topCls = ClassName(foreground);
                focusDrawsOwn = Features.DrawsOwnControls(cls) || Features.DrawsOwnControls(topCls);
                focusAdobe = Features.SeparatesBackspaces(topCls);
                watch.FocusMoved();
            }
            if (focusIsEdit && (Native.GetWindowLong(focus, Native.GWL_STYLE) & Native.ES_PASSWORD) != 0)
                return Win32Password;
            return focusDrawsOwn ? DrawsOwnControls : NormalControl;
        }

        // Windows names no window in front (it does that for a moment while one window loses
        // its place), or the window is gone. What is known about the last control is dropped,
        // so that this key cannot go to that control as a message. Until v0.4.6 it did.
        int NoFocus(IntPtr foreground)
        {
            lastFocus = IntPtr.Zero;
            lastControl = IntPtr.Zero;
            lastFocusTop = foreground;
            focusIsEdit = false;
            focusDrawsOwn = false;
            focusAdobe = false;
            focusByMessage = false;
            focusLimit = 0;
            return NormalControl;
        }

        // How long a question to an edit box may take. A box that does not answer is handled
        // as a box with no limit, which is what every version before v0.4.4 did.
        const uint AskBoxMs = 15;

        // The length limit of a Win32 edit box, or 0 when it has none that typing could reach.
        // An edit box with no limit set answers 30,000 or more.
        static int EditLimit(IntPtr edit)
        {
            // In a window that is not Unicode the limit counts bytes and the length that
            // Windows reports can be too high, so such a box is left as before.
            if (!Native.IsWindowUnicode(edit)) return 0;
            IntPtr limit;
            if (Native.SendMessageTimeout(edit, Native.EM_GETLIMITTEXT, IntPtr.Zero, IntPtr.Zero,
                    Native.SMTO_ABORTIFHUNG, AskBoxMs, out limit) == IntPtr.Zero) return 0;
            long n = limit.ToInt64();
            return n > 0 && n <= Features.SmallBoxLimit ? (int)n : 0;
        }

        // Asks the focused Win32 edit box for two numbers, its length and the ends of its
        // selection, and never for its text. False for a box with no small limit, which is
        // never asked, and for a box that does not answer in time.
        bool AskBox(out long length, out long start, out long end)
        {
            length = 0;
            start = 0;
            end = 0;
            if (focusLimit == 0 || lastFocus == IntPtr.Zero) return false;
            IntPtr count, selection;
            if (Native.SendMessageTimeout(lastFocus, Native.WM_GETTEXTLENGTH, IntPtr.Zero, IntPtr.Zero,
                    Native.SMTO_ABORTIFHUNG, AskBoxMs, out count) == IntPtr.Zero) return false;
            if (Native.SendMessageTimeout(lastFocus, Native.EM_GETSEL, IntPtr.Zero, IntPtr.Zero,
                    Native.SMTO_ABORTIFHUNG, AskBoxMs, out selection) == IntPtr.Zero) return false;
            length = count.ToInt64();
            long ends = selection.ToInt64();
            start = ends & 0xFFFF;
            end = (ends >> 16) & 0xFFFF;
            return true;
        }

        // True when the focused Win32 edit box is full and has no selection. Such a box drops
        // every new character, also the filler that an edit starts with, and the Backspace
        // meant for the filler then deleted a letter ("toois" gave "ối" in a box for three
        // letters).
        bool BoxIsFull()
        {
            long length, start, end;
            return AskBox(out length, out start, out end) && Features.BoxDropsText(focusLimit, length, start, end);
        }

        // Sends an edit as keys, and the ending key again when there is one. A Win32 edit box
        // with a limit drops what the edit puts past the limit: after "too" in a box for three
        // letters, "l" types "ool" and the box keeps "oo". The word on the screen is then not
        // the word the Composer holds, so the word ends there. Until v0.4.6 it ended only when
        // the box was full before the key, and the next Backspace deleted a letter too many.
        bool SendToBox(Edit e, Native.KBDLLHOOKSTRUCT? replay)
        {
            if (e == null) return true;
            long length, start, end;
            bool asked = AskBox(out length, out start, out end);
            bool full = asked && Features.BoxDropsText(focusLimit, length, start, end);
            bool tooLong = asked && Features.BoxOverflows(focusLimit, length, Math.Abs(end - start),
                e.Backspaces, e.Text.Length + (replay.HasValue ? 1 : 0));
            bool sent = Send(e, replay, full || focusAdobe, focusAdobe);
            if (tooLong) ClearWord();
            return sent;
        }

        // A window that refuses a message gets keys from then on, as every other window.
        bool Post(uint msg, int wParam, uint lParam)
        {
            if (Native.SendNotifyMessage(lastFocus, msg, new IntPtr(wParam), new IntPtr(unchecked((int)lParam)))) return true;
            focusByMessage = false;
            Reset();
            return false;
        }

        bool PostChar(char c)
        {
            return Post(Native.WM_CHAR, c, 1);
        }

        // A key press and its release as two messages. Notepad's editor deletes on the
        // Backspace key message and starts a line on the Enter key message; the characters
        // 8 and 13 do nothing there.
        bool PostKey(int vk, uint scan)
        {
            if (!Post(Native.WM_KEYDOWN, vk, 1u | scan << 16)) return false;
            Post(Native.WM_KEYUP, vk, 0xC0000001u | scan << 16);
            return true; // the press reached the window
        }

        // An edit as messages: the Backspaces, then the text. No filler: this editor has no
        // suggestion that a filler would have to replace. The messages do not wait for the
        // window, so a window that hangs cannot hold the hook. False only when the window took
        // none of it. When it took a part, the key that caused the edit is not passed on, as
        // in Send.
        bool PostEdit(Edit e)
        {
            if (e == null) return true;
            for (int i = 0; i < e.Backspaces; i++)
                if (!PostKey(0x08, 0x0E)) return i > 0;
            string text = e.Text;
            for (int i = 0; i < text.Length; i++)
                if (!PostChar(text[i])) return i > 0 || e.Backspaces > 0;
            return true;
        }

        // How long the hook waits for the window before a Backspace or Enter message that
        // follows Ctrl or Alt, and how long the first key after Ctrl or Alt waits.
        const uint CatchUpMs = 50, GlanceMs = 2;

        // To a window, Ctrl counts as down from the moment the window takes the press from its
        // queue until it takes the release. A message does not wait in that queue. So a
        // Backspace message that came while the release still waited was Ctrl+Backspace to
        // Notepad, and Notepad deleted a whole word. That takes a Notepad that is behind right
        // after a shortcut, a long paste for one. Alt+Backspace is "undo" in the same way.
        //
        // After Ctrl or Alt the hook therefore sends the window an empty message and waits for
        // the answer. A window answers between two keys, so an answer at once, some time after
        // the release, comes from a window that keeps up. A late answer, or one straight
        // after the release, comes from a window that was busy: it gets a moment to take the
        // keys that wait, and is asked once more. The message is empty and the answer says
        // nothing but that the window answered.
        //
        // False when the window did not answer in time. wait: the key in hand needs the
        // answer (a Backspace or Enter message follows). Without it the hook only looks.
        bool Settled(bool wait)
        {
            if (!modifierSeen) return true;
            if (waitedOut) return false;
            uint ms = wait ? CatchUpMs : GlanceMs;
            long perMs = Stopwatch.Frequency / 1000;
            long start = Stopwatch.GetTimestamp();
            bool busy = start - modifierAt < 5 * perMs; // the release may still be on its way
            IntPtr answer;
            bool ok = Native.SendMessageTimeout(lastFocus, Native.WM_NULL, IntPtr.Zero, IntPtr.Zero,
                Native.SMTO_ABORTIFHUNG, ms, out answer) != IntPtr.Zero;
            if (ok && (busy || Stopwatch.GetTimestamp() - start >= perMs))
            {
                if (!wait) return false;
                Thread.Sleep(1);
                ok = Native.SendMessageTimeout(lastFocus, Native.WM_NULL, IntPtr.Zero, IntPtr.Zero,
                    Native.SMTO_ABORTIFHUNG, ms, out answer) != IntPtr.Zero;
            }
            if (!ok)
            {
                if (wait) waitedOut = true;
                return false;
            }
            modifierSeen = false;
            return true;
        }

        // An edit that deletes goes as messages only when the window has shown that it keeps
        // up (Settled). When it does not answer in time, the edit is dropped and the word
        // stays as it was typed: "ba" and "a" then give "baa", not "bâ".
        Edit Deliverable(Edit e)
        {
            if (e == null || e.Backspaces == 0 || Settled(true)) return e;
            ClearWord();
            return null;
        }

        // What ToUnicodeEx says about a key on the keyboard layout of the focused window: the
        // count of characters, or a number below zero for a dead key. Flag 4: Windows keeps
        // its own keyboard state as it is. The character is in keyChars[0].
        int Translate(uint vk, uint scan, bool shift, bool ctrl, bool alt)
        {
            return Translate(vk, scan, shift, ctrl, alt, Native.GetKeyboardLayout(focusThread));
        }

        int Translate(uint vk, uint scan, bool shift, bool ctrl, bool alt, IntPtr layout)
        {
            Array.Clear(keyState, 0, keyState.Length);
            if (shift) keyState[0x10] = 0x80;
            if (ctrl) keyState[0x11] = 0x80;
            if (alt) keyState[0x12] = 0x80;
            if ((Native.GetKeyState(0x14) & 1) != 0) keyState[0x14] = 1;
            return Native.ToUnicodeEx(vk, scan, keyState, keyChars, keyChars.Length, 4, layout);
        }

        // A key pressed with Ctrl, Alt or the Windows key, for a control that takes messages.
        // AltGr with a key that types one character sends that character as a message. As a
        // real key it could land after letters typed later, which go as messages: with Polish
        // "mąka" typed fast Notepad showed "mka" and the "ą" at the end of the line. A dead
        // key goes as the real key, and the key after it has to as well (Handle). False when
        // the key has to go as the real key.
        bool PostAltGr(uint vk, uint scan, bool shift, bool ctrl, bool alt, bool win, IntPtr layout)
        {
            int n = Translate(vk, scan, shift, ctrl, alt, layout);
            char typed = n == 1 ? keyChars[0] : '\0';
            deadKey = n < 0;
            char plain = '\0';
            if (Features.AltGrAsCharacter(ctrl, alt, win, n, typed, plain))
            {
                // The same key without Ctrl and Alt. A key that types the same either way, as
                // Space does, is no AltGr character and stays a real key.
                if (Translate(vk, scan, shift, false, false, layout) == 1) plain = keyChars[0];
            }
            Array.Clear(keyChars, 0, keyChars.Length); // no typed character stays in the buffer
            return Features.AltGrAsCharacter(ctrl, alt, win, n, typed, plain) && PostChar(typed);
        }

        // The key that was just pressed, as a message, so that it keeps its place after the
        // characters sent before it. False when it has to go as the real key.
        bool PostTyped(uint vk, uint scan, bool shift)
        {
            int n = 0;
            if (vk != 0x08 && vk != 0x0D && vk != 0x09) n = Translate(vk, scan, shift, false, false);
            char typed = n == 1 ? keyChars[0] : '\0';
            Array.Clear(keyChars, 0, keyChars.Length); // no typed character stays in the buffer
            // A dead key goes as the real key, and the key after it has to as well (Handle).
            if (n < 0) deadKey = true;
            switch (Features.MessageKind(vk, shift, n, typed))
            {
                case Features.KeyAsBackspace: return Settled(true) && PostKey(0x08, 0x0E);
                case Features.KeyAsEnter: return Settled(true) && PostKey(0x0D, 0x1C);
                case Features.KeyAsCharacter: return PostChar(vk == 0x09 ? '\t' : typed);
                default: return false;
            }
        }

        string ClassName(IntPtr window)
        {
            StringBuilder cls = clsBuf;
            if (cls == null) { cls = new StringBuilder(128); clsBuf = cls; }
            cls.Length = 0;
            int n = Native.GetClassName(window, cls, cls.Capacity);
            return n > 0 ? cls.ToString(0, n) : "";
        }

        static char MapKey(uint vk, bool shift)
        {
            if (vk >= 0x41 && vk <= 0x5A) // A-Z
            {
                bool caps = (Native.GetKeyState(0x14) & 1) != 0;
                char c = (char)('a' + (vk - 0x41));
                return shift ^ caps ? char.ToUpperInvariant(c) : c;
            }
            if (vk >= 0x30 && vk <= 0x39 && !shift) return (char)vk; // 0-9
            if (vk >= 0x60 && vk <= 0x69) return (char)('0' + (vk - 0x60)); // numpad 0-9
            return '\0';
        }

        // Populates the reusable SendInput array with the edit and optional replayed ending key.
        // separate puts a key that types nothing (Features.Separator) before each Backspace, and
        // after the edit when it ends with one (Features.SeparatesBackspaces).
        int BuildInputs(Edit e, Native.KBDLLHOOKSTRUCT? replay, bool noFiller, bool separate)
        {
            int backspaces = e != null ? e.Backspaces : 0;
            int textLen = e != null ? e.Text.Length : 0;
            int total = (backspaces > 0 ? (backspaces + 2) * 2 : 0) + textLen * 2 + (replay.HasValue ? 2 : 0);
            if (separate && backspaces > 0) total += (backspaces + 2) * 2;
            if (total == 0) return 0;

            Native.INPUT[] buf = inputBuf;
            if (buf == null || buf.Length < total)
            {
                int cap = 64;
                while (cap < total) cap <<= 1;
                buf = new Native.INPUT[cap];
                inputBuf = buf;
            }

            int pos = 0;
            if (e != null)
            {
                // Browser address bars and Explorer select inline autocomplete text after the
                // cursor, and a Backspace then deletes that selection instead of a letter
                // ("tooi" gave "toôi" in Chrome). Typing a filler character first replaces any
                // selection; one extra Backspace removes the filler. With no selection, the
                // filler goes in and comes straight out. A full box with no selection would
                // drop the filler (BoxIsFull), so there the edit has none.
                if (backspaces > 0)
                {
                    if (!noFiller)
                    {
                        SetKey(ref buf[pos++], 0, Filler, Native.KEYEVENTF_UNICODE);
                        SetKey(ref buf[pos++], 0, Filler, Native.KEYEVENTF_UNICODE | Native.KEYEVENTF_KEYUP);
                    }
                    int bs = noFiller ? backspaces : backspaces + 1;
                    for (int i = 0; i < bs; i++)
                    {
                        if (separate)
                        {
                            SetKey(ref buf[pos++], Features.Separator, 0, 0);
                            SetKey(ref buf[pos++], Features.Separator, 0, Native.KEYEVENTF_KEYUP);
                        }
                        SetKey(ref buf[pos++], 0x08, 0, 0);
                        SetKey(ref buf[pos++], 0x08, 0, Native.KEYEVENTF_KEYUP);
                    }
                    if (separate && textLen == 0) // the user's next Backspace must not follow this one
                    {
                        SetKey(ref buf[pos++], Features.Separator, 0, 0);
                        SetKey(ref buf[pos++], Features.Separator, 0, Native.KEYEVENTF_KEYUP);
                    }
                }
                string text = e.Text;
                for (int i = 0; i < textLen; i++)
                {
                    char c = text[i];
                    SetKey(ref buf[pos++], 0, c, Native.KEYEVENTF_UNICODE);
                    SetKey(ref buf[pos++], 0, c, Native.KEYEVENTF_UNICODE | Native.KEYEVENTF_KEYUP);
                }
            }
            if (replay.HasValue)
            {
                Native.KBDLLHOOKSTRUCT k = replay.Value;
                uint ext = (k.flags & 1u) != 0 ? Native.KEYEVENTF_EXTENDEDKEY : 0u;
                SetKey(ref buf[pos++], (ushort)k.vkCode, (ushort)k.scanCode, ext);
                SetKey(ref buf[pos++], (ushort)k.vkCode, (ushort)k.scanCode, ext | Native.KEYEVENTF_KEYUP);
            }
            return pos;
        }

        static void SetKey(ref Native.INPUT input, ushort vk, ushort scan, uint flags)
        {
            input.type = Native.INPUT_KEYBOARD;
            input.u.ki.wVk = vk;
            input.u.ki.wScan = scan;
            input.u.ki.dwFlags = flags;
            input.u.ki.time = 0;
            input.u.ki.dwExtraInfo = OwnTag;
        }

        // Sends one edit in a single SendInput batch, then the swallowed ending key if any,
        // so the Backspaces can never eat that key. A held Shift stays in effect for the key.
        // Returns false when Windows took none of it; the caller then lets the real key through.
        bool Send(Edit e, Native.KBDLLHOOKSTRUCT? replay, bool noFiller, bool separate)
        {
            int count = BuildInputs(e, replay, noFiller, separate);
            if (count == 0) return true;
            uint sent = Native.SendInput((uint)count, inputBuf, InputSize);
            // The buffer is used again for the next edit. Until then it holds no typed text.
            Array.Clear(inputBuf, 0, count);
            if (sent == count) return true;
            Reset(); // Windows blocked the edit, so the screen is unknown
            return sent != 0;
        }

        // Takes both hooks out. Any thread may call it: the crash handler does, from the
        // thread that failed, so that an app that is ending holds no key back.
        public void Unhook()
        {
            closed = true;
            IntPtr key = keyHook, mouse = mouseHook;
            keyHook = IntPtr.Zero;
            mouseHook = IntPtr.Zero;
            if (key != IntPtr.Zero) Native.UnhookWindowsHookEx(key);
            if (mouse != IntPtr.Zero) Native.UnhookWindowsHookEx(mouse);
        }

        public void Dispose()
        {
            Unhook();
            watch.Dispose();
        }
    }


    [SuppressUnmanagedCodeSecurity]
    static class Native
    {
        public const int WH_KEYBOARD_LL = 13, WH_MOUSE_LL = 14;
        public const int WM_KEYDOWN = 0x100, WM_KEYUP = 0x101, WM_SYSKEYDOWN = 0x104, WM_SYSKEYUP = 0x105;
        public const int WM_LBUTTONDOWN = 0x201, WM_RBUTTONDOWN = 0x204, WM_MBUTTONDOWN = 0x207, WM_XBUTTONDOWN = 0x20B;
        public const uint INPUT_KEYBOARD = 1, KEYEVENTF_EXTENDEDKEY = 0x1, KEYEVENTF_KEYUP = 0x2, KEYEVENTF_UNICODE = 0x4;
        public const uint EVENT_SYSTEM_FOREGROUND = 0x0003, WINEVENT_OUTOFCONTEXT = 0x0000;
        public const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
        public const uint TOKEN_QUERY = 0x0008;
        public const int TokenIntegrityLevel = 25;
        public const int GWL_STYLE = -16, ES_PASSWORD = 0x20;
        public const uint WM_GETTEXTLENGTH = 0x000E, EM_GETSEL = 0x00B0, EM_GETLIMITTEXT = 0x00D5, SMTO_ABORTIFHUNG = 0x0002;
        public const uint WM_CHAR = 0x0102;
        public const int SM_CXSMICON = 49;
        public const uint WM_DESTROY = 0x0002, WM_CLOSE = 0x0010, WM_ENDSESSION = 0x0016, WM_TIMER = 0x0113;
        public const uint WM_NULL = 0x0000, WM_CONTEXTMENU = 0x007B, WM_LBUTTONUP = 0x0202, WM_LBUTTONDBLCLK = 0x0203, WM_RBUTTONUP = 0x0205;
        public const uint NIN_BALLOONUSERCLICK = 0x0405;
        public const uint NIM_ADD = 0, NIM_MODIFY = 1, NIM_DELETE = 2;
        public const uint NIF_MESSAGE = 0x1, NIF_ICON = 0x2, NIF_TIP = 0x4, NIF_INFO = 0x10, NIIF_INFO = 0x1;
        public const uint MF_STRING = 0x0000, MF_GRAYED = 0x0001, MF_CHECKED = 0x0008, MF_SEPARATOR = 0x0800;
        public const uint TPM_RIGHTBUTTON = 0x0002, TPM_NONOTIFY = 0x0080, TPM_RETURNCMD = 0x0100;
        public const uint MB_OK = 0x00000000, MB_ICONERROR = 0x00000010, MB_ICONINFORMATION = 0x00000040;
        public const uint MB_YESNO = 0x00000004, MB_TOPMOST = 0x00040000;
        public const int IDYES = 6;
        public const uint CF_UNICODETEXT = 13, GMEM_MOVEABLE = 0x0002;
        public const int TDF_ALLOW_DIALOG_CANCELLATION = 0x0008, IDCANCEL = 2;

        public delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);
        public delegate void WinEventDelegate(IntPtr hWinEventHook, uint eventType, IntPtr hwnd,
            int idObject, int idChild, uint dwEventThread, uint dwmsEventTime);
        public delegate IntPtr WndProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

        [StructLayout(LayoutKind.Sequential)]
        public struct POINT { public int x, y; }

        [StructLayout(LayoutKind.Sequential)]
        public struct MSG { public IntPtr hwnd; public uint message; public IntPtr wParam, lParam; public uint time; public POINT pt; }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct WNDCLASSEX
        {
            public uint cbSize, style;
            public WndProc lpfnWndProc;
            public int cbClsExtra, cbWndExtra;
            public IntPtr hInstance, hIcon, hCursor, hbrBackground;
            public string lpszMenuName, lpszClassName;
            public IntPtr hIconSm;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct NOTIFYICONDATA
        {
            public int cbSize;
            public IntPtr hWnd;
            public uint uID, uFlags, uCallbackMessage;
            public IntPtr hIcon;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
            public string szTip;
            public uint dwState, dwStateMask;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
            public string szInfo;
            public uint uTimeoutOrVersion;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)]
            public string szInfoTitle;
            public uint dwInfoFlags;
            public Guid guidItem;
            public IntPtr hBalloonIcon;
        }

        [StructLayout(LayoutKind.Sequential)]
        public struct LASTINPUTINFO { public uint cbSize, dwTime; }

        [StructLayout(LayoutKind.Sequential)]
        public struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr dwExtraInfo; }

        [StructLayout(LayoutKind.Sequential)]
        public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }

        [StructLayout(LayoutKind.Sequential)]
        public struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }

        [StructLayout(LayoutKind.Explicit)]
        public struct InputUnion { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }

        [StructLayout(LayoutKind.Sequential)]
        public struct INPUT { public uint type; public InputUnion u; }

        [StructLayout(LayoutKind.Sequential)]
        public struct RECT { public int left, top, right, bottom; }

        [StructLayout(LayoutKind.Sequential)]
        public struct GUITHREADINFO
        {
            public int cbSize, flags;
            public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
            public RECT rcCaret;
        }

        [StructLayout(LayoutKind.Sequential, Pack = 1, CharSet = CharSet.Unicode)]
        public struct TASKDIALOGCONFIG
        {
            public uint cbSize;
            public IntPtr hwndParent;
            public IntPtr hInstance;
            public int dwFlags;
            public int dwCommonButtons;
            [MarshalAs(UnmanagedType.LPWStr)] public string pszWindowTitle;
            public IntPtr hMainIcon;
            [MarshalAs(UnmanagedType.LPWStr)] public string pszMainInstruction;
            [MarshalAs(UnmanagedType.LPWStr)] public string pszContent;
            public uint cButtons;
            public IntPtr pButtons;
            public int nDefaultButton;
            public uint cRadioButtons;
            public IntPtr pRadioButtons;
            public int nDefaultRadioButton;
            public IntPtr pszVerificationText;
            public IntPtr pszExpandedInformation;
            public IntPtr pszExpandedControlText;
            public IntPtr pszCollapsedControlText;
            public IntPtr hFooterIcon;
            public IntPtr pszFooter;
            public IntPtr pfCallback;
            public IntPtr lpCallbackData;
            public uint cxWidth;
        }

        [DllImport("user32.dll", SetLastError = true)]
        public static extern IntPtr SetWindowsHookEx(int idHook, HookProc fn, IntPtr hMod, uint threadId);
        [DllImport("user32.dll")]
        public static extern bool UnhookWindowsHookEx(IntPtr hook);
        [DllImport("user32.dll")]
        public static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll")]
        public static extern uint SendInput(uint count, INPUT[] inputs, int size);
        // The time of the last key or mouse event in this session. One number, and it does
        // not say which key.
        [DllImport("user32.dll")]
        public static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
        [DllImport("user32.dll")]
        public static extern short GetAsyncKeyState(int vk);
        [DllImport("user32.dll")]
        public static extern short GetKeyState(int vk);
        [DllImport("user32.dll")]
        public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")]
        public static extern bool DestroyIcon(IntPtr icon);
        [DllImport("user32.dll")]
        public static extern IntPtr SetWinEventHook(uint eventMin, uint eventMax, IntPtr hmodWinEventProc,
            WinEventDelegate lpfnWinEventProc, uint idProcess, uint idThread, uint dwFlags);
        [DllImport("user32.dll")]
        public static extern bool UnhookWinEvent(IntPtr hWinEventHook);
        [DllImport("user32.dll")]
        public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern int GetClassName(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);
        [DllImport("user32.dll")]
        public static extern bool GetGUIThreadInfo(uint idThread, ref GUITHREADINFO info);
        [DllImport("user32.dll", EntryPoint = "GetWindowLongW")]
        public static extern int GetWindowLong(IntPtr hWnd, int index);
        [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW")]
        public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam, uint flags, uint timeout, out IntPtr result);
        [DllImport("user32.dll")]
        public static extern bool IsWindowUnicode(IntPtr hWnd);
        [DllImport("user32.dll", EntryPoint = "SendNotifyMessageW")]
        public static extern bool SendNotifyMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
        // Unicode: without it .NET handed Windows a buffer of bytes, and a character outside
        // the Western code page came back as another one (the Greek "α" as "±").
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern int ToUnicodeEx(uint vk, uint scan, byte[] keyState, [Out, MarshalAs(UnmanagedType.LPArray)] char[] buffer, int size, uint flags, IntPtr layout);
        [DllImport("user32.dll")]
        public static extern IntPtr GetKeyboardLayout(uint thread);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
        public static extern IntPtr GetModuleHandle(string name);
        [DllImport("kernel32.dll")]
        public static extern uint GetCurrentProcessId();
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern bool QueryFullProcessImageName(IntPtr hProcess, int dwFlags,
            StringBuilder lpExeName, ref int lpdwSize);
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern bool CloseHandle(IntPtr hObject);
        [DllImport("advapi32.dll", SetLastError = true)]
        public static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
        [DllImport("advapi32.dll", SetLastError = true)]
        public static extern bool GetTokenInformation(IntPtr token, int infoClass, IntPtr info, int length, out int needed);
        [DllImport("advapi32.dll")]
        public static extern IntPtr GetSidSubAuthorityCount(IntPtr sid);
        [DllImport("advapi32.dll")]
        public static extern IntPtr GetSidSubAuthority(IntPtr sid, uint index);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern uint GetModuleFileName(IntPtr hModule, StringBuilder lpFilename, uint nSize);
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern ushort RegisterClassEx(ref WNDCLASSEX lpwcx);
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern bool UnregisterClass(string lpClassName, IntPtr hInstance);
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern IntPtr CreateWindowEx(uint dwExStyle, string lpClassName, string lpWindowName,
            uint dwStyle, int x, int y, int nWidth, int nHeight,
            IntPtr hWndParent, IntPtr hMenu, IntPtr hInstance, IntPtr lpParam);
        [DllImport("user32.dll")]
        public static extern bool DestroyWindow(IntPtr hWnd);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern IntPtr DefWindowProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern int GetMessage(out MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax);
        [DllImport("user32.dll")]
        public static extern bool TranslateMessage(ref MSG lpMsg);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern IntPtr DispatchMessage(ref MSG lpMsg);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll")]
        public static extern void PostQuitMessage(int nExitCode);
        [DllImport("user32.dll")]
        public static extern UIntPtr SetTimer(IntPtr hWnd, UIntPtr nIDEvent, uint uElapse, IntPtr lpTimerFunc);
        [DllImport("user32.dll")]
        public static extern bool KillTimer(IntPtr hWnd, UIntPtr uIDEvent);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern uint RegisterWindowMessage(string lpString);
        [DllImport("user32.dll")]
        public static extern bool SetForegroundWindow(IntPtr hWnd);
        [DllImport("user32.dll")]
        public static extern bool GetCursorPos(out POINT lpPoint);
        [DllImport("user32.dll")]
        public static extern IntPtr CreatePopupMenu();
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern bool AppendMenu(IntPtr hMenu, uint uFlags, UIntPtr uIDNewItem, string lpNewItem);
        [DllImport("user32.dll")]
        public static extern uint TrackPopupMenuEx(IntPtr hMenu, uint uFlags, int x, int y, IntPtr hwnd, IntPtr lptpm);
        [DllImport("user32.dll")]
        public static extern bool DestroyMenu(IntPtr hMenu);
        [DllImport("user32.dll")]
        public static extern int GetSystemMetrics(int nIndex);
        [DllImport("user32.dll")]
        public static extern IntPtr CreateIconFromResourceEx(byte[] presbits, uint dwResSize, bool fIcon,
            uint dwVer, int cxDesired, int cyDesired, uint flags);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern int MessageBox(IntPtr hWnd, string text, string caption, uint type);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        public static extern bool Shell_NotifyIcon(uint dwMessage, ref NOTIFYICONDATA lpData);
        [DllImport("comctl32.dll", CharSet = CharSet.Unicode)]
        public static extern int TaskDialogIndirect(ref TASKDIALOGCONFIG config, out int button, IntPtr radio, IntPtr verify);
        [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr owner);
        [DllImport("user32.dll")] public static extern bool EmptyClipboard();
        [DllImport("user32.dll")] public static extern IntPtr SetClipboardData(uint format, IntPtr mem);
        [DllImport("user32.dll")] public static extern bool CloseClipboard();
        [DllImport("kernel32.dll")] public static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
        [DllImport("kernel32.dll")] public static extern IntPtr GlobalLock(IntPtr mem);
        [DllImport("kernel32.dll")] public static extern bool GlobalUnlock(IntPtr mem);
        [DllImport("kernel32.dll")] public static extern IntPtr GlobalFree(IntPtr mem);
    }
}
