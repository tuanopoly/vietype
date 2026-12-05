// Pure decision logic for word-end rules (auto-restore, shortcuts), per-app state
// tracking and the hook check. No Win32, WinForms or registry I/O, so EngineTests can cover it.

using System;
using System.Collections.Generic;

namespace Vietype
{
    public static class Features
    {
        public static Dictionary<string, string> DefaultShortcuts()
        {
            return new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
            {
                { "ko", "không" },
                { "dc", "được" },
                { "vn", "Việt Nam" },
                { "ng", "người" },
                { "bn", "bạn" },
                { "mn", "mọi người" }
            };
        }

        // An edit box with no limit set reports 30,000 characters (a plain Win32 box) or 32,767
        // (a WinForms box). A limit up to this one was set by the program, and typing can
        // reach it.
        public const int SmallBoxLimit = 29999;

        // True when a Win32 edit box drops every new character: it has a limit, it is full, and
        // no text is selected. With a selection the box takes a character, because the
        // character replaces the selection.
        public static bool BoxDropsText(long limit, long length, long selectionStart, long selectionEnd)
        {
            return limit > 0 && limit <= SmallBoxLimit && length >= limit && selectionStart == selectionEnd;
        }

        // True when a Win32 edit box with a limit cannot hold all that an edit leaves in it.
        // selected is the length of the selection, which the first new character replaces.
        // added counts the characters of the edit and the ending key that follows it.
        public static bool BoxOverflows(long limit, long length, long selected, int backspaces, int added)
        {
            if (limit <= 0 || limit > SmallBoxLimit) return false;
            return length - selected - backspaces + added > limit;
        }

        // The editor of Windows 11 Notepad. When Notepad is behind, it runs a Backspace key at
        // once and puts in the typed characters later, and it gives a Unicode key the value of
        // a later one. An edit sent as keys then comes out wrong ("chả" gave "ảảả"). Window
        // messages sent to this control are handled one by one in the order sent, so in it
        // every character and every edit goes as a message.
        public static bool TakesMessages(string cls)
        {
            return string.Equals(cls, "RichEditD2DPT", StringComparison.OrdinalIgnoreCase);
        }

        // Adobe Photoshop's type tool drops a Backspace that comes right after another one,
        // also when the first was the user's own: "ab", then an edit of two Backspaces and "ac",
        // gave "aac" in 8 of 40 rounds. A key that types nothing between them fixed every round
        // (0 of 320 wrong, scratch/probe/PsProbe.cs, Photoshop 28.0). Such a window also gets no
        // filler, which only adds a second Backspace; it has no inline completion to replace.
        public static bool SeparatesBackspaces(string windowClass)
        {
            return string.Equals(windowClass, "Photoshop", StringComparison.Ordinal);
        }

        // The key that goes between Backspaces for SeparatesBackspaces: 0xFF has no meaning on
        // any keyboard layout, so it types nothing and runs no command.
        public const ushort Separator = 0xFF;

        // How a key that the word logic lets through goes to a control that takes messages.
        public const int KeyAsItIs = 0, KeyAsCharacter = 1, KeyAsBackspace = 2, KeyAsEnter = 3;

        // translated is what ToUnicodeEx said: the count of characters, and the first one.
        // Only a key that types exactly one visible character goes as a character message. A
        // key that types nothing (an arrow, F5), a dead key and Shift+Tab stay real keys.
        public static int MessageKind(uint vk, bool shift, int translated, char first)
        {
            if (vk == 0x08) return KeyAsBackspace;
            if (vk == 0x0D) return KeyAsEnter;
            if (vk == 0x09) return shift ? KeyAsItIs : KeyAsCharacter;
            if (translated != 1) return KeyAsItIs;
            return first >= ' ' && first != 0x7F ? KeyAsCharacter : KeyAsItIs;
        }

        // A key pressed with Ctrl and Alt down, which is AltGr on a French, German or Polish
        // keyboard. It goes as a character message only when the layout gives it exactly one
        // visible character that the key does not type on its own: "@" for AltGr+Q on a German
        // keyboard. A shortcut with the Windows key, a dead key, a key that types nothing and
        // a key that types the same character with or without AltGr stay real keys.
        public static bool AltGrAsCharacter(bool ctrl, bool alt, bool win, int translated, char first, char plain)
        {
            if (!ctrl || !alt || win || translated != 1) return false;
            return first >= ' ' && first != 0x7F && first != plain;
        }

        // Integrity levels order programs: 0x2000 for a normal one, 0x3000 for one that runs as
        // Administrator. Windows shows the keys typed in a window to no keyboard hook of a
        // process below that window's own, so the app cannot type there. A level of 0 means
        // Windows did not say, and then nothing is claimed.
        public static bool KeysHidden(int ownLevel, int frontLevel)
        {
            return ownLevel > 0 && frontLevel > ownLevel;
        }

        // The notification about such a window is shown once, and only while Vietnamese is
        // on: with Vietnamese off the user expects plain letters there.
        public static bool AdminNoticeDue(bool vietnameseOn, bool shownBefore)
        {
            return vietnameseOn && !shownBefore;
        }

        // True for a key that is worth a question to another program about a password field:
        // a letter or digit, or Backspace or a word-end key while a word is being typed. With
        // no word, Space, Enter, Tab and Backspace change nothing here. Asked anyway, a Space
        // on a "Next" button got a "no" for the button, and that answer then counted for the
        // password field the page opened.
        public static bool AsksAboutPassword(uint vk, char ch, bool shift, int wordLength)
        {
            if (ch != '\0') return true;
            return wordLength > 0 && (vk == 0x08 || IsWordEndKey(vk, shift));
        }

        // True for keys that end a word and should trigger shortcuts or auto-restore:
        // Space, Enter, Tab, US punctuation keys and shifted digits.
        public static bool IsWordEndKey(uint vk, bool shift)
        {
            if (vk == 0x20 || vk == 0x0D || vk == 0x09) return true; // Space, Enter, Tab
            if (shift && vk >= 0x30 && vk <= 0x39) return true;      // ! @ # $ % ^ & * ( )
            if (vk >= 0xBA && vk <= 0xC0) return true;               // ; = , - . / `
            if (vk >= 0xDB && vk <= 0xDE) return true;               // [ \ ] '
            if (vk == 0xE2) return true;                             // ISO < >
            if (vk == 0x6A || vk == 0x6B || vk == 0x6D || vk == 0x6E || vk == 0x6F) return true;
            return false;
        }

        // True for the keys that end a sentence or a clause on a US layout: . , ; : ? !
        // Only these, Space, Enter and Tab fire a text shortcut.
        public static bool IsSentenceMark(uint vk, bool shift)
        {
            if (vk == 0xBE || vk == 0xBC || vk == 0x6E) return !shift; // . , and numpad .
            if (vk == 0xBA) return true;                               // ; :
            if (vk == 0xBF || vk == 0x31) return shift;                // ? !
            return false;
        }

        public const int MaxShortcutKey = 32, MaxExpansion = 200, MaxShortcuts = 500;

        // A shortcut key is what the user types as one word, so it holds no space.
        public static bool IsShortcutKey(string key)
        {
            if (string.IsNullOrEmpty(key) || key.Length > MaxShortcutKey) return false;
            foreach (char c in key)
                if (char.IsWhiteSpace(c) || char.IsControl(c)) return false;
            return true;
        }

        // An expansion is typed into the app in front, so it never holds Enter, Tab,
        // Backspace or another control character, whatever the registry says.
        public static string CleanExpansion(string text)
        {
            if (string.IsNullOrEmpty(text)) return "";
            var sb = new System.Text.StringBuilder(text.Length);
            foreach (char c in text)
            {
                if (char.IsControl(c) || c == (char)0x2028 || c == (char)0x2029) continue;
                if (sb.Length == MaxExpansion) break;
                sb.Append(c);
            }
            return sb.ToString().Trim();
        }

        // Ignores vietype itself and Windows shell/taskbar/tray windows so clicking the
        // tray icon still applies to the last real application the user was in.
        // True for a window whose program draws its own controls, so no window style says
        // which one is a password box: Chromium (Chrome, Edge, Cốc Cốc, Electron apps,
        // WebView2), Firefox, WPF, Store and WinUI apps, Qt, the Windows Security prompt and
        // the old Internet Explorer control that some programs still embed. For these the
        // hook asks UI Automation (PasswordWatch). Every other window keeps the Win32 check.
        public static bool DrawsOwnControls(string windowClass)
        {
            if (string.IsNullOrEmpty(windowClass)) return false;
            return windowClass.StartsWith("Chrome_", StringComparison.Ordinal)
                || windowClass == "MozillaWindowClass"
                || windowClass.StartsWith("HwndWrapper[", StringComparison.Ordinal)
                || windowClass == "ApplicationFrameWindow"
                || windowClass == "Windows.UI.Core.CoreWindow"
                || windowClass == "WinUIDesktopWin32WindowClass"
                || windowClass == "Credential Dialog Xaml Host"
                || windowClass == "Internet Explorer_Server"
                || (windowClass.StartsWith("Qt", StringComparison.Ordinal)
                    && windowClass.IndexOf("QWindow", StringComparison.Ordinal) > 0);
        }

        public static bool IsIgnoredWindow(string exeName, string className, string ownExeName)
        {
            if (string.IsNullOrEmpty(exeName)) return true;
            if (!string.IsNullOrEmpty(ownExeName) &&
                string.Equals(exeName, ownExeName, StringComparison.OrdinalIgnoreCase))
                return true;
            if (string.Equals(exeName, "explorer.exe", StringComparison.OrdinalIgnoreCase))
            {
                bool isFileExplorer =
                    string.Equals(className, "CabinetWClass", StringComparison.OrdinalIgnoreCase) ||
                    string.Equals(className, "#32770", StringComparison.OrdinalIgnoreCase);
                return !isFileExplorer;
            }
            return false;
        }
    }

    public sealed class AppStateTracker
    {
        public bool Enabled;
        readonly Dictionary<string, bool> states = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
        string currentApp;

        public AppStateTracker()
        {
            Enabled = true;
        }

        public void Load(IDictionary<string, bool> saved)
        {
            states.Clear();
            if (saved == null) return;
            foreach (KeyValuePair<string, bool> kv in saved)
            {
                if (!string.IsNullOrEmpty(kv.Key))
                    states[kv.Key] = kv.Value;
            }
        }

        public void SetCurrentApp(string exeName)
        {
            if (!string.IsNullOrEmpty(exeName))
                currentApp = exeName;
        }

        // Updates the current app and returns its saved on/off state when one exists
        // and per-app memory is enabled; returns null when the current state should stay.
        public bool? OnAppActivated(string exeName)
        {
            if (string.IsNullOrEmpty(exeName)) return null;
            currentApp = exeName;
            if (!Enabled) return null;
            bool saved;
            if (states.TryGetValue(exeName, out saved)) return saved;
            return null;
        }

        // Records a user toggle for the current real app. Returns the exe name to persist,
        // or null when per-app memory is off or no app is active yet.
        public string RecordToggle(bool newEnabled)
        {
            if (!Enabled || string.IsNullOrEmpty(currentApp)) return null;
            states[currentApp] = newEnabled;
            return currentApp;
        }
    }

    // Windows removes a low-level hook, without a word, when the hook's thread does not answer
    // in time. The app then types no Vietnamese and does not know it. A timer on the hook's
    // thread calls Tick once a second, with the time of the last input that Windows saw
    // (GetLastInputInfo) and the time of the last call to each hook. Tick says when to put
    // the hooks in again:
    //   Stalled: the timer itself came late, so the thread did not answer for a while. That
    //     is what makes Windows remove a hook.
    //   Unseen: Windows saw input that neither hook saw, at two ticks in a row.
    //   Refresh: the hooks are 30 minutes old and nobody has typed or moved the mouse for 5
    //     seconds. Windows counts the late answers of a hook over its whole life and removes
    //     it at the eleventh (measured on Windows 11 build 26300). A new hook starts at zero.
    // Input that no hook of this app can see looks the same as a dead hook: keys typed in an
    // Administrator window, on the lock screen or at a UAC prompt, and touch input that makes
    // no mouse event. So a false alarm has to cost nothing. The caller puts new hooks in and
    // then removes the old ones, and Windows says whether an old one was still there. After
    // an Unseen alarm that found the old hooks in place, the next one waits, longer each
    // time, until a hook sees input again.
    // All times are tick counts (Environment.TickCount), compared by their difference, so
    // the wrap after 24.9 days does not matter.
    public sealed class HookWatch
    {
        public const int TickMs = 1000;     // the timer's period
        public const int LateMs = 250;      // a tick this late counts as a stall
        public const int SlackMs = 100;     // how much newer than the last hook call the input must be
        public const int FirstWaitMs = 2000, MaxWaitMs = 30000;
        public const int RefreshMs = 30 * 60 * 1000, QuietMs = 5000;

        public const int None = 0, Stalled = 1, Unseen = 2, Refresh = 3;

        int lastTick;
        bool hasTick;
        int noted;            // the input time that no hook had seen at the tick before
        bool hasNoted;
        int falseAlarms;      // Unseen alarms in a row that found both hooks in place
        int notBefore;        // no Unseen alarm before this time
        bool waiting;         // notBefore is still ahead; cleared at the first tick after it, so
                              // a PC left alone for 24.9 days cannot wrap the comparison
        int installedAt;      // when the hooks went in last

        public int FalseAlarms { get { return falseAlarms; } }

        // The hooks went in for the first time.
        public void Started(int now)
        {
            lastTick = now;
            hasTick = true;
            hasNoted = false;
            falseAlarms = 0;
            waiting = false;
            installedAt = now;
        }

        // now: the time of this tick. lastInput: the time of the last input in this session.
        // lastKey, lastMouse: the time of the last call to each hook.
        public int Tick(int now, int lastInput, int lastKey, int lastMouse)
        {
            bool late = hasTick && unchecked(now - lastTick) > TickMs + LateMs;
            lastTick = now;
            hasTick = true;
            if (waiting && unchecked(now - notBefore) >= 0) waiting = false;
            int seen = unchecked(lastKey - lastMouse) > 0 ? lastKey : lastMouse;
            // A hook was called after the last install, so the hooks work and the input that
            // nobody saw is over.
            if (falseAlarms > 0 && unchecked(seen - installedAt) > 0) falseAlarms = 0;
            if (late)
            {
                hasNoted = false;
                return Stalled;
            }
            if (unchecked(lastInput - seen) <= SlackMs)
            {
                hasNoted = false;
                return Old(now, lastInput);
            }
            // The input noted at the tick before is still newer than every hook call. A call
            // that was only on its way then has arrived by now.
            if (hasNoted && unchecked(noted - seen) > SlackMs)
            {
                if (falseAlarms > 0 && waiting)
                {
                    noted = lastInput;
                    return Old(now, lastInput);
                }
                hasNoted = false;
                return Unseen;
            }
            noted = lastInput;
            hasNoted = true;
            return Old(now, lastInput);
        }

        int Old(int now, int lastInput)
        {
            return unchecked(now - installedAt) >= RefreshMs && unchecked(now - lastInput) >= QuietMs ? Refresh : None;
        }

        // The caller put the hooks in again. wasGone: Windows no longer knew one of the old ones.
        public void Installed(int now, int why, bool wasGone)
        {
            installedAt = now;
            hasNoted = false;
            if (wasGone) falseAlarms = 0;
            else if (why == Unseen)
            {
                if (falseAlarms < 30) falseAlarms++;
                int wait = FirstWaitMs;
                for (int i = 1; i < falseAlarms && wait < MaxWaitMs; i++) wait *= 2;
                if (wait > MaxWaitMs) wait = MaxWaitMs;
                notBefore = unchecked(now + wait);
                waiting = true;
            }
        }

        // After a reinstall, must the hook forget the word it holds? Yes when keys may have
        // reached the app without the word logic: an old hook was gone, Windows saw input
        // that no hook saw, or the thread stalled. In a stall of more than 300 ms Windows
        // passes a key-down on to the app, and its key-up can still reach the hook when the
        // thread wakes, so the input looks seen. The word "a", then "b" lost that way, then
        // "a" would type "aâ" over "aba".
        public static bool Forget(int why, bool wasGone, bool unseen)
        {
            return wasGone || unseen || why == Stalled;
        }
    }
}
