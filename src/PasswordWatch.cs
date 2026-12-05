// Tells the keyboard hook whether the keyboard focus is in a password field that is not a
// Win32 control: a web page in Chrome, Edge or Firefox, an Electron or WPF app, a Windows
// Security prompt. Such a field has no window style to read, so this asks Windows UI
// Automation, the interface that screen readers use, one yes-or-no question about the
// focused element: "is this a password field?" (UIA_IsPasswordPropertyId). It never asks
// for the field's text, name or value.
//
// The question goes to the other program, and Windows does not allow that kind of call
// from inside a keyboard hook. So a worker thread asks, and the hook waits for the answer
// for at most WaitMs. An answer costs 1 to 2 ms once the other program has answered before.
// When no answer comes in time the key is handled as before, and a late "yes" still
// counts for the keys after it.
//
// The worker thread and the UI Automation library start with the first question, so they
// cost nothing until the user types in such a window.

using System;
using System.Runtime.InteropServices;
using System.Security;
using System.Threading;

namespace Vietype
{
    sealed class PasswordWatch : IDisposable
    {
        public const int WaitMs = 40;    // the longest one key waits for an answer
        public const int FreshMs = 300;  // a key asks again when the answer is older than this
        public const int SettleMs = 250; // a program may take this long to move its focus after a key or a click

        static readonly long qpcFreq = InitQpcFreq();
        static readonly long qpcStart = ReadQpc();

        [SuppressUnmanagedCodeSecurity, DllImport("kernel32.dll")]
        static extern bool QueryPerformanceCounter(out long value);
        [SuppressUnmanagedCodeSecurity, DllImport("kernel32.dll")]
        static extern bool QueryPerformanceFrequency(out long value);

        static long InitQpcFreq()
        {
            long f;
            return QueryPerformanceFrequency(out f) && f > 0 ? f : 1000;
        }

        static long ReadQpc()
        {
            long c;
            QueryPerformanceCounter(out c);
            return c;
        }

        static long NowMs()
        {
            long elapsed = ReadQpc() - qpcStart;
            return (elapsed / qpcFreq) * 1000L + ((elapsed % qpcFreq) * 1000L) / qpcFreq;
        }

        readonly object sync = new object();
        readonly Func<bool> probe;       // tests put their own question here
        readonly PasswordState state = new PasswordState();
        Thread worker;
        bool stop;

        public PasswordWatch() : this(null) { }

        public PasswordWatch(Func<bool> probe) { this.probe = probe; }

        // A click, a key such as Tab or a window change may have moved the focus.
        // The answer in hand is then for another field.
        public void FocusMoved()
        {
            lock (sync) state.FocusMoved(NowMs());
        }

        // True when the focused element says it is a password field. PasswordState decides when
        // a key has to ask again; this method sends the question and waits a short time for it.
        public bool IsPassword()
        {
            lock (sync)
            {
                if (stop) return false;
                int want = state.KeyNeedsQuestion(NowMs());
                if (want != 0)
                {
                    if (worker == null)
                    {
                        worker = new Thread(Run) { IsBackground = true, Name = "vietype password watch" };
                        worker.SetApartmentState(ApartmentState.MTA);
                        worker.Start();
                    }
                    Monitor.PulseAll(sync);
                    if (state.WaitsForAnswers)
                    {
                        long until = NowMs() + WaitMs;
                        while (!state.Handled(want))
                        {
                            long left = until - NowMs();
                            if (left <= 0) break;
                            Monitor.Wait(sync, (int)left);
                        }
                        if (!state.Handled(want)) state.WaitTimedOut();
                    }
                }
                return state.Verdict;
            }
        }

        void Run()
        {
            IUIAutomation uia = null;
            while (true)
            {
                int ask, gen;
                lock (sync)
                {
                    while (!state.HasQuestion && !stop) Monitor.Wait(sync);
                    if (stop) return;
                    state.TakeQuestion(out ask, out gen);
                }
                long start = NowMs();
                // 1 yes, 0 no, -1 no answer. A question that failed leaves the answer open, so
                // the next key asks again. Until v0.4.1 it counted as "no" for the whole word.
                int answer = -1;
                try
                {
                    answer = probe != null ? (probe() ? 1 : 0) : Ask(ref uia);
                }
                catch (Exception)
                {
                    uia = null; // make a new connection for the next question
                }
                lock (sync)
                {
                    state.Answer(ask, gen, answer, start, NowMs());
                    Monitor.PulseAll(sync);
                }
            }
        }

        const int UIA_IsPasswordPropertyId = 30019;

        static int Ask(ref IUIAutomation uia)
        {
            if (uia == null) uia = (IUIAutomation)new CUIAutomation();
            IUIAutomationElement element;
            if (uia.GetFocusedElement(out element) != 0 || element == null) return -1;
            try
            {
                object value;
                if (element.GetCurrentPropertyValue(UIA_IsPasswordPropertyId, out value) != 0) return -1;
                return value is bool && (bool)value ? 1 : 0;
            }
            finally
            {
                Marshal.ReleaseComObject(element);
            }
        }

        public void Dispose()
        {
            lock (sync)
            {
                stop = true;
                Monitor.PulseAll(sync);
            }
        }
    }

    // What the password watch knows and decides, with no thread, no clock and no call to
    // Windows. Every method gets the time as a number, so tests\PropertyTests.cs can try every
    // order of keys, focus moves and answers. PasswordWatch calls it under its lock.
    sealed class PasswordState
    {
        int focusGen;                    // goes up at each event that can move the focus
        int asks, handledAsk;            // questions asked by the hook, and the last one the worker took
        int answeredGen = -1, answeredAsk;
        long askedAt;                    // when the question of the answer in hand went out
        long movedAt = -PasswordWatch.SettleMs; // the last event that can move the focus; none yet
        bool password;
        bool lastSlow;                   // the last answer took longer than WaitMs, or is still out

        public void FocusMoved(long now)
        {
            focusGen++;
            movedAt = now;
        }

        // A key arrived. Returns the number of the question to send, or 0 when the answer in
        // hand still holds.
        public int KeyNeedsQuestion(long now)
        {
            bool known = answeredGen == focusGen;
            // Tab, Enter and a click reach the hook before the other program has moved its
            // focus. A "no" asked that soon may be about the field the focus was leaving,
            // so the next key asks again.
            bool early = known && !password && askedAt - movedAt < PasswordWatch.SettleMs;
            // A page may move the focus on its own, also in the middle of a word (a login page
            // that shows its password step once its server has answered). So an answer is
            // checked again when it is older than FreshMs. The age counts from the moment
            // the question went out, because that is when the other program looked.
            bool old = known && now - askedAt >= PasswordWatch.FreshMs;
            if (!known || early || old) return ++asks;
            return 0;
        }

        // After a slow answer the hook stops waiting until answers are fast again, so a
        // program that answers slowly never slows typing down.
        public bool WaitsForAnswers { get { return !lastSlow; } }

        public bool Handled(int ask) { return handledAsk >= ask; }

        // The question is still out: the program is slow, or it hangs.
        public void WaitTimedOut() { lastSlow = true; }

        // With no new answer, the last one holds as long as the focus did not move.
        public bool Verdict { get { return answeredGen == focusGen && password; } }

        public bool HasQuestion { get { return handledAsk != asks; } }

        public void TakeQuestion(out int ask, out int gen)
        {
            ask = asks;
            gen = focusGen;
        }

        // answer: 1 yes, 0 no, -1 the question failed.
        public void Answer(int ask, int gen, int answer, long askedAtMs, long now)
        {
            handledAsk = ask;
            lastSlow = now - askedAtMs > PasswordWatch.WaitMs;
            if (gen == focusGen && answer >= 0) // otherwise the focus moved while the question was out
            {
                password = answer == 1;
                answeredGen = gen;
                answeredAsk = ask;
                askedAt = askedAtMs;
            }
        }
    }

    // The two UI Automation interfaces, cut down to the methods this app calls. The methods
    // before them are listed only to keep the order Windows expects; they are never called.

    [ComImport, Guid("ff48dba4-60ef-4201-aa87-54103eef594e")]
    class CUIAutomation { }

    [ComImport, Guid("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IUIAutomation
    {
        [PreserveSig] int CompareElements(IntPtr a, IntPtr b, out int same);
        [PreserveSig] int CompareRuntimeIds(IntPtr a, IntPtr b, out int same);
        [PreserveSig] int GetRootElement(out IntPtr root);
        [PreserveSig] int ElementFromHandle(IntPtr hwnd, out IntPtr element);
        [PreserveSig] int ElementFromPoint(long point, out IntPtr element);
        [PreserveSig] int GetFocusedElement([MarshalAs(UnmanagedType.Interface)] out IUIAutomationElement element);
    }

    [ComImport, Guid("d22108aa-8ac5-49a5-837b-37bbb3d7591e"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IUIAutomationElement
    {
        [PreserveSig] int SetFocus();
        [PreserveSig] int GetRuntimeId(out IntPtr ids);
        [PreserveSig] int FindFirst(int scope, IntPtr condition, out IntPtr found);
        [PreserveSig] int FindAll(int scope, IntPtr condition, out IntPtr found);
        [PreserveSig] int FindFirstBuildCache(int scope, IntPtr condition, IntPtr cache, out IntPtr found);
        [PreserveSig] int FindAllBuildCache(int scope, IntPtr condition, IntPtr cache, out IntPtr found);
        [PreserveSig] int BuildUpdatedCache(IntPtr cache, out IntPtr updated);
        [PreserveSig] int GetCurrentPropertyValue(int propertyId, out object value);
    }
}
