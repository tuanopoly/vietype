// Tray icon, menu, per-app watcher and settings. Settings live in HKCU\Software\vietype.
// "Start with Windows" adds one value under HKCU\...\Run, and only when ticked.
// Uses native Win32 window, Shell_NotifyIcon and popup menu so System.Windows.Forms and
// System.Drawing are not loaded unless the user opens "Sửa gõ tắt...".

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32;

[assembly: System.Reflection.AssemblyTitle("vietype")]
[assembly: System.Reflection.AssemblyProduct("vietype")]
[assembly: System.Reflection.AssemblyDescription("Gõ tiếng Việt Telex và VNI")]
[assembly: System.Reflection.AssemblyVersion("0.6.0.0")]
[assembly: System.Reflection.AssemblyFileVersion("0.6.0.0")]

namespace Vietype
{
    static class Program
    {
        public const string Version = "0.6.0";

        // "--crash-test <kind>" makes the app fail on purpose, for tests\live.ps1 crash. See
        // TrayApp.CrashTest.
        [STAThread]
        static void Main(string[] args)
        {
            if (args.Length == 1 && args[0] == UpdateCheck.ChildSwitch) { Environment.Exit(UpdateCheck.Child()); return; }
            Crash.Install();
            string crashTest = args.Length == 2 && args[0] == "--crash-test" ? args[1] : null;
            bool first;
            Mutex mutex;
            try
            {
                mutex = new Mutex(true, "Local\\vietype-single-instance", out first);
            }
            catch (Exception)
            {
                // UnauthorizedAccessException: a copy run as Administrator holds it. Any other
                // error also means the name is taken, and must not end in a crash window.
                mutex = null;
                first = false;
            }
            using (mutex)
            {
                if (!first)
                {
                    Native.MessageBox(IntPtr.Zero,
                        "vietype đang chạy rồi. Tìm biểu tượng V hoặc E ở khay hệ thống, góc dưới bên phải.",
                        "vietype", Native.MB_OK | Native.MB_ICONINFORMATION);
                    return;
                }
                Crash.Single = mutex;
                bool started = false;
                try
                {
                    using (var app = new TrayApp(crashTest))
                    {
                        started = true;
                        app.Run();
                    }
                }
                catch (Exception ex)
                {
                    // Dispose has run by now, so the hooks and the icon are gone.
                    Crash.Fatal(ex, started ? CrashReport.OnUiThread : CrashReport.AtStart);
                }
            }
        }
    }

    // What the app does with an error that no code caught (roadmap R2). An error that ends
    // the app: take the hooks out first, so that no key waits for an app that is ending, then
    // write the report, tell the user, offer to start again, and exit. Exit comes from here
    // and not from the .NET runtime, so that Windows Error Reporting does not start and make
    // a memory dump, which could hold the word being typed. An error that does not end the
    // app (a menu command, the shortcut editor, a task nobody waited for): write the report
    // and tell the user. The report is CrashReport's; this class never reads an error's text.
    static class Crash
    {
        public static Mutex Single;            // the single-instance mutex, closed before a restart
        public static TrayApp App;
        const long RestartAfterMs = 10000;     // no offer to start again for an app that failed this soon
        const int MaxSmall = 3;                // reports per run for errors that do not end the app
        static readonly long startedAt = Stopwatch.GetTimestamp();
        static int ending, small;

        const string StopText = "vietype gặp lỗi và phải dừng lại. Từ lúc này bạn không gõ được tiếng Việt " +
            "cho tới khi mở lại vietype.";
        const string StartText = "vietype không chạy được.";
        const string SmallText = "vietype gặp một lỗi nhưng vẫn đang chạy.";
        const string ReportText = "\n\nBáo cáo lỗi đã được ghi vào file:\n{0}\n\n" +
            "File này chỉ có tên lỗi, vị trí lỗi trong mã nguồn, phiên bản vietype và phiên bản Windows. " +
            "Nó không chứa phím hay chữ bạn đã gõ. Nếu được, hãy dán nội dung file này vào một báo cáo lỗi ở github.com/tuanopoly/vietype/issues.";
        const string NoReportText = "\n\nvietype không ghi được file báo cáo lỗi.";
        const string AskText = "\n\nMở lại vietype ngay bây giờ?";

        public static void Install()
        {
            AppDomain.CurrentDomain.UnhandledException += delegate (object s, UnhandledExceptionEventArgs e)
            {
                Fatal(e.ExceptionObject as Exception, CrashReport.OnOtherThread);
            };
            // .NET keeps the app alive after such an error and calls this from its finalizer thread.
            TaskScheduler.UnobservedTaskException += delegate (object s, UnobservedTaskExceptionEventArgs e)
            {
                e.SetObserved();
                Small(e.Exception, CrashReport.InTask);
            };
        }

        static long RanMs()
        {
            return (Stopwatch.GetTimestamp() - startedAt) * 1000 / Stopwatch.Frequency;
        }

        public static void Fatal(Exception error, int place)
        {
            // A second thread that fails while the first one tells the user waits for the exit.
            if (Interlocked.Exchange(ref ending, 1) != 0) Thread.Sleep(Timeout.Infinite);
            try { if (App != null) App.LetGo(); }
            catch (Exception) { }
            long ran = RanMs();
            string path = CrashReport.Save(error, place, true, Program.Version, ran);
            bool offer = place != CrashReport.AtStart && ran >= RestartAfterMs;
            string text = (place == CrashReport.AtStart ? StartText : StopText) +
                (path != null ? string.Format(ReportText, path) : NoReportText) + (offer ? AskText : "");
            int answer = Native.MessageBox(IntPtr.Zero, text, "vietype",
                (offer ? Native.MB_YESNO : Native.MB_OK) | Native.MB_ICONERROR | Native.MB_TOPMOST);
            if (offer && answer == Native.IDYES)
            {
                try
                {
                    // Closed, not released: this may be another thread than the one that owns
                    // it. The new copy can then take the name.
                    if (Single != null) Single.Close();
                    Process.Start(new ProcessStartInfo(TrayApp.GetExecutablePath()) { UseShellExecute = false });
                }
                catch (Exception) { }
            }
            Environment.Exit(1);
        }

        // Writes the report and asks the app's own thread to show the message. False after
        // the third one of a run: an error that comes back again and again says nothing new.
        public static bool Small(Exception error, int place)
        {
            if (Interlocked.Increment(ref small) > MaxSmall) return false;
            string path = CrashReport.Save(error, place, false, Program.Version, RanMs());
            TrayApp app = App;
            if (app != null) app.PostError(path != null);
            return true;
        }

        public static void ShowSmall(bool saved)
        {
            Native.MessageBox(IntPtr.Zero,
                SmallText + (saved ? string.Format(ReportText, CrashReport.FilePath) : NoReportText),
                "vietype", Native.MB_OK | Native.MB_ICONERROR | Native.MB_TOPMOST);
        }
    }

    sealed class TrayApp : IDisposable
    {
        const string SettingsKey = @"Software\vietype";
        const string AppsKey = @"Software\vietype\Apps";
        const string ShortcutsKey = @"Software\vietype\Shortcuts";
        const string UsageKey = @"Software\vietype\Usage";
        const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
        const string WindowClassName = "VietypeTrayMessageWindow";

        const uint WM_APP_TRAY = 0x8001;
        const uint WM_APP_TOGGLE = 0x8002;
        const uint WM_APP_TABLES = 0x8003;
        // A question from a test: how often did the hooks go in again, and how often was an
        // old hook gone. The answer is two counts and nothing else.
        const uint WM_APP_HOOKS = 0x8004;
        const uint WM_APP_ERROR = 0x8005;
        const uint WM_APP_UPDATE = 0x8006;   // the update check ended; lParam is its exit code
        const uint TrayIconId = 1;
        const uint TrayRetryTimer = 1;
        const uint HookTimer = 2;
        const uint CrashTestTimer = 3;
        const uint CrashTestMs = 10500;
        const int TrayRetryMs = 2000, TrayRetryMax = 30;
        const string TablesWarning = "Không đọc được bảng từ trong vietype.exe, nên vietype không tự nhận " +
            "được tiếng Anh. File đã hỏng: hãy tải lại vietype từ GitHub.";
        // Shown once, the first time a window that hides its keys comes to the front. Windows 11
        // shows four lines of a text, about 130 characters, and cuts the rest.
        const string HookNoticeTitle = "vietype không nhận được phím";
        const string HookNoticeText = "Windows đã ngắt vietype khỏi bàn phím và vietype chưa nối lại được. " +
            "Hãy bấm chuột phải vào biểu tượng, chọn Thoát, rồi mở lại vietype.";
        const string AdminNoticeTitle = "vietype không gõ được ở cửa sổ này";
        const string AdminNoticeText = "Cửa sổ này chạy bằng quyền cao hơn (Administrator), nên Windows " +
            "không cho vietype gõ ở đó. Thông báo này chỉ hiện một lần.";
        const string UpdateNoticeTitle = "vietype sẽ tự kiểm tra bản mới";
        const string UpdateNoticeText = "Từ mai, mỗi ngày một lần, vietype hỏi GitHub xem có bản mới chưa, " +
            "không gửi gì khác. Tắt ở menu chuột phải: \"Tự kiểm tra bản mới\".";
        const string UpdateNewTitle = "Có bản vietype mới: {0}";
        const string UpdateNewText = "Bạn đang dùng bản {0}. Bấm vào thông báo này để mở trang tải về " +
            "trên GitHub. vietype không tự tải hay tự cài gì.";
        const string UpdateTip = " (có bản mới {0})";
        const string CopiedText = "Đã chép số liệu sử dụng vào bảng tạm. Đây là toàn bộ những gì đã chép:\n\n{0}\n" +
            "Muốn gửi, hãy dán (Ctrl+V) vào tin nhắn cho người làm vietype hoặc vào một issue ở github.com/tuanopoly/vietype/issues.";
        const string CopyFailedText = "Không chép được vào bảng tạm. Hãy thử lại.";
        const int IntegrityBufferBytes = 256;

        const uint CmdOn = 1, CmdTelex = 2, CmdVni = 3, CmdNewStyle = 4, CmdAutoDetect = 5;
        const uint CmdFlip = 6, CmdPerApp = 7, CmdPassword = 8, CmdShortcuts = 9, CmdEditShortcuts = 10;
        const uint CmdStartup = 11, CmdAbout = 12, CmdExit = 13, CmdUpdate = 14;
        const int AboutCopy = 101, AboutOpen = 102;

        readonly KeyboardHook hook;
        readonly AppStateTracker appMemory = new AppStateTracker();
        Native.WinEventDelegate winEventProc; // kept as a field so the GC never collects it
        Native.WndProc wndProc;               // kept as a field so the GC never collects it
        readonly uint ownPid;
        readonly string ownExePath;
        readonly string ownExeName;
        uint wmTaskbarCreated;
        readonly IntPtr hInstance;
        readonly StringBuilder exePathBuf = new StringBuilder(1024);
        readonly StringBuilder clsNameBuf = new StringBuilder(256);

        IntPtr hwnd;
        IntPtr winEventHook;
        IntPtr iconOn, iconOff;
        bool trayAdded;
        bool trayRetrying;                             // a timer adds the icon again until Explorer takes it
        int trayRetries;
        bool closing;                                  // Dispose runs, so a destroyed window is expected
        volatile bool tablesFailed;                    // the word tables did not load
        bool tablesWarned;
        bool skipNextClick;                            // the second half of a double click
        bool startupChecked;
        Dictionary<string, string> shortcuts = Features.DefaultShortcuts();
        // Run as administrator, the app can type into admin windows. A shortcut table that any
        // normal program can write would then be a way into those windows, so it is not used.
        readonly bool elevated = IsElevated();
        readonly int ownIntegrity;                     // the integrity level of this process, 0 when unknown
        bool keysHidden;                               // the window in front belongs to a process above this one
        bool adminNoticeShown;                         // the one-time notification about such a window was shown
        readonly string crashTest;                     // the kind of error to make on purpose, or null
        bool updateOn = true;                // "Tự kiểm tra bản mới"
        bool updateNoticeShown;              // the one-time notice was shown
        long updateLast;                     // UTC ticks of the last attempt or of the notice, 0 for none
        bool updateAsked;                    // a check has ended at least once
        int updateResult;                    // its exit code, 0 for no answer
        int updateTold;                      // the version code announced last
        bool updateBusy;                     // a check is out
        bool updateBalloon;                  // the notification on screen is the new-version one
        int settled;                         // ticks since the start or the last late tick
        volatile Process updateChild;        // the second process while it runs
        readonly Usage usage = new Usage();
        bool usageLoaded;
        int usageTicks;
        int toggles;                                    // Ctrl+Shift switches since the start
        int seenWords, seenFlips, seenRestores, seenToggles;

        public TrayApp(string crashTest)
        {
            this.crashTest = crashTest;
            ownPid = Native.GetCurrentProcessId();
            ownIntegrity = IntegrityOf(ownPid);
            ownExePath = GetExecutablePath();
            ownExeName = Path.GetFileName(ownExePath);
            hInstance = Native.GetModuleHandle(null);
            hook = new KeyboardHook();
            Crash.App = this;
            try
            {
                Start();
            }
            catch (Exception)
            {
                Dispose(); // no hook and no icon stay behind an app that did not start
                throw;
            }
        }

        // After an error that ends the app, on whatever thread it happened: no hook and no
        // icon stay behind. The window goes when the process does.
        public void LetGo()
        {
            hook.Unhook();
            RemoveTrayIcon();
        }

        public void PostError(bool saved)
        {
            IntPtr w = hwnd;
            if (w != IntPtr.Zero) Native.PostMessage(w, WM_APP_ERROR, new IntPtr(saved ? 1 : 0), IntPtr.Zero);
        }

        // "--crash-test <kind>": the app fails on purpose 10.5 seconds after its start, so
        // that tests\live.ps1 crash can see what a user would see. start: before the hooks
        // go in. ui: in the window procedure. thread: on a thread of its own. task: in a
        // task that nobody waits for. command: where a menu command runs.
        void CrashTest()
        {
            if (crashTest == "ui") throw new InvalidOperationException();
            if (crashTest == "thread")
            {
                var t = new Thread((ThreadStart)delegate { throw new InvalidOperationException(); });
                t.Name = "vietype crash test";
                t.Start();
            }
            if (crashTest == "task")
            {
                Task.Factory.StartNew(delegate { throw new InvalidOperationException(); });
                Thread.Sleep(300);
                GC.Collect();
                GC.WaitForPendingFinalizers();
            }
        }

        void Start()
        {
            if (crashTest == "start") throw new InvalidOperationException();
            // Load the word tables on one short-lived thread instead of the CLR ThreadPool so
            // typing works immediately and no idle ThreadPool worker threads stay around.
            var loader = new Thread((ThreadStart)delegate
            {
                bool ok = false;
                try
                {
                    LangModel m = LangModel.FromResource();
                    hook.Composer.Model = m;
                    ok = m != null;
                }
                catch (Exception) { }
                if (!ok)
                {
                    // Without the tables the app still types, but it cannot tell English from
                    // Vietnamese. Until v0.4.1 nothing told the user.
                    tablesFailed = true;
                    Thread.MemoryBarrier();
                    IntPtr w = hwnd;
                    if (w != IntPtr.Zero) Native.PostMessage(w, WM_APP_TABLES, IntPtr.Zero, IntPtr.Zero);
                }
            });
            loader.IsBackground = true;
            loader.Name = "vietype table loader";
            loader.Start();

            bool firstRun = false;
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(SettingsKey)) firstRun = k == null;
                LoadSettings();
                LoadAppStates();
                LoadShortcuts();
            }
            catch (Exception) { } // settings that cannot be read: run with the defaults

            string initialApp = GetRealAppExe(Native.GetForegroundWindow());
            if (initialApp != null)
            {
                bool? saved = appMemory.OnAppActivated(initialApp);
                if (saved.HasValue) hook.Enabled = saved.Value;
            }
            WatchIntegrity(Native.GetForegroundWindow());

            winEventProc = OnForegroundEvent;
            winEventHook = Native.SetWinEventHook(
                Native.EVENT_SYSTEM_FOREGROUND, Native.EVENT_SYSTEM_FOREGROUND,
                IntPtr.Zero, winEventProc, 0, 0, Native.WINEVENT_OUTOFCONTEXT);

            wmTaskbarCreated = Native.RegisterWindowMessage("TaskbarCreated");
            wndProc = OnWndProc;
            var wc = new Native.WNDCLASSEX
            {
                cbSize = (uint)Marshal.SizeOf(typeof(Native.WNDCLASSEX)),
                lpfnWndProc = wndProc,
                hInstance = hInstance,
                lpszClassName = WindowClassName
            };
            Native.RegisterClassEx(ref wc);
            hwnd = Native.CreateWindowEx(0, WindowClassName, "vietype", 0, 0, 0, 0, 0,
                IntPtr.Zero, IntPtr.Zero, hInstance, IntPtr.Zero);
            if (hwnd == IntPtr.Zero)
                throw new InvalidOperationException("Windows did not create the message window.");

            // The hook runs inside Windows' input path, so it posts a message to the UI thread and returns at once.
            hook.ToggleRequested += delegate { Native.PostMessage(hwnd, WM_APP_TOGGLE, IntPtr.Zero, IntPtr.Zero); };
            hook.ReportErrorsTo(hwnd, WM_APP_ERROR);

            iconOn = MakeIcon(true);
            iconOff = MakeIcon(false);

            // Point the start-up entry at this copy only when the saved copy is gone, so a
            // copy opened once from another folder does not take over start-up.
            string savedStart = StartupPath();
            startupChecked = savedStart != null;
            if (savedStart != null && !File.Exists(savedStart.Trim('"'))) SetStartup(true);

            AddOrUpdateTray(false, null, null);

            if (firstRun)
            {
                SaveSettings();
                AddOrUpdateTray(true, "vietype đang chạy",
                    "Bấm Ctrl+Shift hoặc bấm vào biểu tượng để bật, tắt tiếng Việt. Bấm chuột phải để chọn Telex hay VNI.");
            }
            Thread.MemoryBarrier();
            if (tablesFailed) WarnAboutTables();

            hook.Install(); // last, so the hook's thread is free to answer from its first key on
            Native.SetTimer(hwnd, new UIntPtr(HookTimer), HookWatch.TickMs, IntPtr.Zero);
            if (crashTest != null) Native.SetTimer(hwnd, new UIntPtr(CrashTestTimer), CrashTestMs, IntPtr.Zero);
        }

        void WarnAboutTables()
        {
            if (tablesWarned) return;
            tablesWarned = true;
            AddOrUpdateTray(true, "vietype thiếu bảng từ", TablesWarning);
        }

        public void Run()
        {
            Native.MSG msg;
            while (Native.GetMessage(out msg, IntPtr.Zero, 0, 0) > 0)
            {
                Native.TranslateMessage(ref msg);
                Native.DispatchMessage(ref msg);
            }
        }

        IntPtr OnWndProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam)
        {
            // A request to close (taskkill without /f, an installer) ends the app as "Thoát"
            // does. In v0.4.1 the window went away and the app stayed, with its hook and with
            // no icon.
            if (msg == Native.WM_CLOSE)
            {
                Native.PostQuitMessage(0);
                return IntPtr.Zero;
            }
            if (msg == Native.WM_DESTROY && !closing)
            {
                RemoveTrayIcon();
                Native.PostQuitMessage(0);
                return Native.DefWindowProc(hWnd, msg, wParam, lParam);
            }
            if (msg == WM_APP_HOOKS)
                return new IntPtr((hook.Reinstalls & 0x7FFF) | (hook.Removed & 0x7FFF) << 16);
            if (msg == Native.WM_ENDSESSION && wParam != IntPtr.Zero)
            {
                try { FlushUsage(false); }
                catch (Exception) { }
                return IntPtr.Zero;
            }
            int timer = msg == Native.WM_TIMER ? wParam.ToInt32() : 0;
            if (timer == CrashTestTimer)
            {
                Native.KillTimer(hwnd, new UIntPtr(CrashTestTimer));
                if (crashTest != "command")
                {
                    CrashTest(); // outside the try below, as an error that nothing catches
                    return IntPtr.Zero;
                }
            }
            bool own = msg == WM_APP_TOGGLE || msg == WM_APP_TRAY || msg == WM_APP_TABLES || msg == WM_APP_ERROR ||
                msg == WM_APP_UPDATE || timer == TrayRetryTimer || timer == HookTimer || timer == CrashTestTimer ||
                (wmTaskbarCreated != 0 && msg == wmTaskbarCreated);
            if (!own) return Native.DefWindowProc(hWnd, msg, wParam, lParam);
            // Windows calls this method, and an error must not travel back into Windows.
            try
            {
                if (msg == WM_APP_TOGGLE)
                {
                    Toggle(true);
                }
                else if (msg == WM_APP_TRAY)
                {
                    uint ev = (uint)(lParam.ToInt64() & 0xFFFF);
                    if (ev == Native.WM_LBUTTONDBLCLK)
                    {
                        skipNextClick = true; // a double click switches once, as it did before v0.4.1
                    }
                    else if (ev == Native.WM_LBUTTONUP)
                    {
                        if (skipNextClick) skipNextClick = false;
                        else Toggle(false);
                    }
                    else if (ev == Native.WM_RBUTTONUP || ev == Native.WM_CONTEXTMENU) ShowContextMenu();
                    else if (ev == Native.NIN_BALLOONUSERCLICK && updateBalloon) { updateBalloon = false; OpenReleases(); }
                }
                else if (msg == WM_APP_TABLES)
                {
                    WarnAboutTables();
                }
                else if (msg == WM_APP_ERROR)
                {
                    if (lParam != IntPtr.Zero) Crash.Small(hook.HookError, CrashReport.InHook);
                    else Crash.ShowSmall(wParam != IntPtr.Zero);
                }
                else if (msg == WM_APP_UPDATE)
                {
                    updateBusy = false;
                    if (updateOn) UpdateAnswer(unchecked((int)lParam.ToInt64()));
                }
                else if (timer == HookTimer)
                {
                    // Once a second: are the hooks still there (roadmap R1)?
                    bool was = hook.Broken;
                    int why = hook.Check();
                    if (hook.Broken && !was) AddOrUpdateTray(true, HookNoticeTitle, HookNoticeText);
                    else if (was && !hook.Broken) Refresh();
                    settled = why == HookWatch.Stalled ? 0 : Math.Min(settled + 1, UpdateCheck.SettleTicks);
                    UpdateTick();
                    if (++usageTicks >= Usage.FlushTicks) { usageTicks = 0; FlushUsage(false); }
                }
                else if (timer == CrashTestTimer)
                {
                    throw new InvalidOperationException();
                }
                else if (msg == Native.WM_TIMER)
                {
                    trayRetries++;
                    AddOrUpdateTray(false, null, null);
                    if (trayAdded || trayRetries >= TrayRetryMax) StopTrayRetry();
                }
                else
                {
                    trayAdded = false; // Explorer started again and lost the icon
                    AddOrUpdateTray(false, null, null);
                }
            }
            catch (Exception ex)
            {
                Crash.Small(ex, CrashReport.InCommand);
            }
            return IntPtr.Zero;
        }

        void ShowContextMenu()
        {
            IntPtr menu = Native.CreatePopupMenu();
            if (menu == IntPtr.Zero) return;
            try
            {
                AddItem(menu, CmdOn, "Bật tiếng Việt\tCtrl+Shift", hook.Enabled, true);
                Native.AppendMenu(menu, Native.MF_SEPARATOR, UIntPtr.Zero, null);
                AddItem(menu, CmdTelex, "Telex", hook.Method == InputMethod.Telex, true);
                AddItem(menu, CmdVni, "VNI", hook.Method == InputMethod.Vni, true);
                Native.AppendMenu(menu, Native.MF_SEPARATOR, UIntPtr.Zero, null);
                AddItem(menu, CmdNewStyle, "Đặt dấu kiểu mới (oà, uý)", hook.NewStyle, true);
                AddItem(menu, CmdAutoDetect, "Tự nhận tiếng Anh và tiếng Việt", hook.AutoDetect, true);
                AddItem(menu, CmdFlip, "Bấm Shift hai lần để đổi chữ vừa gõ", hook.FlipKeyEnabled, true);
                AddItem(menu, CmdPerApp, "Nhớ bật/tắt theo từng ứng dụng", appMemory.Enabled, true);
                AddItem(menu, CmdPassword, "Để nguyên phím trong ô mật khẩu của trình duyệt", hook.PasswordCheck, true);
                AddItem(menu, CmdShortcuts, "Gõ tắt", hook.ShortcutsEnabled, true);
                AddItem(menu, CmdEditShortcuts,
                    elevated ? "Sửa gõ tắt... (không dùng khi chạy bằng quyền Administrator)" : "Sửa gõ tắt...",
                    false, !elevated);
                Native.AppendMenu(menu, Native.MF_SEPARATOR, UIntPtr.Zero, null);
                AddItem(menu, CmdStartup, "Khởi động cùng Windows", startupChecked, true);
                AddItem(menu, CmdUpdate, "Tự kiểm tra bản mới", updateOn, true);
                Native.AppendMenu(menu, Native.MF_SEPARATOR, UIntPtr.Zero, null);
                AddItem(menu, CmdAbout, "Giới thiệu", false, true);
                AddItem(menu, CmdExit, "Thoát", false, true);

                Native.POINT pt;
                Native.GetCursorPos(out pt);
                Native.SetForegroundWindow(hwnd);
                uint cmd = Native.TrackPopupMenuEx(menu,
                    Native.TPM_RIGHTBUTTON | Native.TPM_RETURNCMD | Native.TPM_NONOTIFY,
                    pt.x, pt.y, hwnd, IntPtr.Zero);
                Native.PostMessage(hwnd, Native.WM_NULL, IntPtr.Zero, IntPtr.Zero);
                if (cmd != 0) HandleMenuCommand(cmd);
            }
            finally
            {
                Native.DestroyMenu(menu);
            }
        }

        static void AddItem(IntPtr menu, uint id, string text, bool isChecked, bool enabled)
        {
            uint flags = Native.MF_STRING;
            if (isChecked) flags |= Native.MF_CHECKED;
            if (!enabled) flags |= Native.MF_GRAYED;
            Native.AppendMenu(menu, flags, new UIntPtr(id), text);
        }

        void HandleMenuCommand(uint cmd)
        {
            switch (cmd)
            {
                case CmdOn: Toggle(false); break;
                case CmdTelex: SetMethod(InputMethod.Telex); break;
                case CmdVni: SetMethod(InputMethod.Vni); break;
                case CmdNewStyle:
                    hook.NewStyle = !hook.NewStyle;
                    hook.Reset();
                    SaveSettings();
                    Refresh();
                    break;
                case CmdAutoDetect:
                    hook.AutoDetect = !hook.AutoDetect;
                    hook.Reset();
                    SaveSettings();
                    Refresh();
                    break;
                case CmdFlip:
                    hook.FlipKeyEnabled = !hook.FlipKeyEnabled;
                    SaveSettings();
                    Refresh();
                    break;
                case CmdPerApp:
                    appMemory.Enabled = !appMemory.Enabled;
                    SaveSettings();
                    Refresh();
                    break;
                case CmdPassword:
                    hook.PasswordCheck = !hook.PasswordCheck;
                    hook.Reset();
                    SaveSettings();
                    Refresh();
                    break;
                case CmdShortcuts:
                    hook.ShortcutsEnabled = !hook.ShortcutsEnabled;
                    hook.Reset();
                    SaveSettings();
                    Refresh();
                    break;
                case CmdEditShortcuts: EditShortcuts(); break;
                case CmdStartup: SetStartup(!startupChecked); break;
                case CmdUpdate:
                    updateOn = !updateOn;
                    if (!updateOn) StopUpdateCheck();
                    SaveUpdate();
                    Refresh();
                    break;
                case CmdAbout: ShowAbout(); break;
                case CmdExit: Native.PostQuitMessage(0); break;
            }
        }

        void OnForegroundEvent(IntPtr hWinEventHook, uint eventType, IntPtr hwndFg,
            int idObject, int idChild, uint dwEventThread, uint dwmsEventTime)
        {
            // Windows calls this method, and an error must not travel back into Windows.
            try
            {
                bool shell;
                string exe = GetRealAppExe(hwndFg, out shell);
                // A click on the tray icon puts the taskbar in front, and the menu puts this
                // app's own window there. The window that the user types in is still the one
                // before, so what is known about that window stays. Until v0.4.6 it was
                // dropped, and Vietnamese turned on from the tray icon over an Administrator
                // window gave no notification.
                bool refresh = !shell && WatchIntegrity(hwndFg);
                bool? saved = exe == null ? null : appMemory.OnAppActivated(exe);
                if (saved.HasValue && hook.Enabled != saved.Value)
                {
                    hook.Enabled = saved.Value;
                    hook.Reset();
                    refresh = true;
                }
                if (keysHidden && Features.AdminNoticeDue(hook.Enabled, adminNoticeShown)) ShowAdminNotice();
                else if (refresh) Refresh();
            }
            catch (Exception) { }
        }

        // Notes whether the window in front belongs to a process above this one, such as a
        // window that runs as Administrator. Windows gives the keys typed there to no hook of
        // this process, so the app cannot type there, and until v0.4.4 nothing told the user.
        // Returns true when that changed.
        bool WatchIntegrity(IntPtr front)
        {
            uint pid = 0;
            if (front != IntPtr.Zero) Native.GetWindowThreadProcessId(front, out pid);
            bool hidden = pid != 0 && pid != ownPid && Features.KeysHidden(ownIntegrity, IntegrityOf(pid));
            if (hidden == keysHidden) return false;
            keysHidden = hidden;
            return true;
        }

        // The integrity level of a process: 0x2000 for a normal program, 0x3000 for one that
        // runs as Administrator, 0 when Windows does not say. It is one number from the
        // process's token. Nothing else is read from the token.
        static int IntegrityOf(uint pid)
        {
            IntPtr proc = IntPtr.Zero, token = IntPtr.Zero, buf = IntPtr.Zero;
            try
            {
                proc = Native.OpenProcess(Native.PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
                if (proc == IntPtr.Zero) return 0;
                if (!Native.OpenProcessToken(proc, Native.TOKEN_QUERY, out token)) return 0;
                buf = Marshal.AllocHGlobal(IntegrityBufferBytes);
                int needed;
                if (!Native.GetTokenInformation(token, Native.TokenIntegrityLevel, buf, IntegrityBufferBytes, out needed)) return 0;
                IntPtr sid = Marshal.ReadIntPtr(buf); // the level is the last number of this SID
                int parts = Marshal.ReadByte(Native.GetSidSubAuthorityCount(sid));
                return parts > 0 ? Marshal.ReadInt32(Native.GetSidSubAuthority(sid, (uint)(parts - 1))) : 0;
            }
            catch (Exception) { return 0; }
            finally
            {
                if (buf != IntPtr.Zero) Marshal.FreeHGlobal(buf);
                if (token != IntPtr.Zero) Native.CloseHandle(token);
                if (proc != IntPtr.Zero) Native.CloseHandle(proc);
            }
        }

        void ShowAdminNotice()
        {
            adminNoticeShown = true;
            try
            {
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(SettingsKey))
                    k.SetValue("AdminNotice", 1, RegistryValueKind.DWord);
            }
            catch (Exception) { } // not saved: the notification shows once more after a restart
            AddOrUpdateTray(true, AdminNoticeTitle, AdminNoticeText);
        }

        string GetRealAppExe(IntPtr targetHwnd)
        {
            bool shell;
            return GetRealAppExe(targetHwnd, out shell);
        }

        // Returns the foreground app's exe file name, or null when the window belongs
        // to vietype itself or the Windows taskbar/tray shell. shell is true for those two.
        // Never reads window titles.
        string GetRealAppExe(IntPtr targetHwnd, out bool shell)
        {
            shell = false;
            if (targetHwnd == IntPtr.Zero) return null;
            uint pid;
            Native.GetWindowThreadProcessId(targetHwnd, out pid);
            if (pid == ownPid) shell = true;
            if (pid == 0 || pid == ownPid) return null;

            IntPtr proc = Native.OpenProcess(Native.PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
            if (proc == IntPtr.Zero) return null;
            string exe = null;
            try
            {
                exePathBuf.Length = 0;
                int len = exePathBuf.Capacity;
                if (Native.QueryFullProcessImageName(proc, 0, exePathBuf, ref len) && len > 0)
                    exe = Path.GetFileName(exePathBuf.ToString(0, len));
            }
            finally
            {
                Native.CloseHandle(proc);
            }
            if (string.IsNullOrEmpty(exe)) return null;

            clsNameBuf.Length = 0;
            int clsLen = Native.GetClassName(targetHwnd, clsNameBuf, clsNameBuf.Capacity);
            string className = clsLen > 0 ? clsNameBuf.ToString(0, clsLen) : "";
            if (Features.IsIgnoredWindow(exe, className, ownExeName))
            {
                shell = true;
                return null;
            }
            return exe;
        }

        void Toggle(bool fromHook)
        {
            if (fromHook) toggles++;
            if (fromHook)
            {
                string fgApp = GetRealAppExe(Native.GetForegroundWindow());
                if (fgApp != null) appMemory.SetCurrentApp(fgApp);
            }
            hook.Enabled = !hook.Enabled;
            hook.Reset();
            string appToSave = appMemory.RecordToggle(hook.Enabled);
            if (appToSave != null) SaveAppState(appToSave, hook.Enabled);
            SaveSettings();
            // Someone who turns Vietnamese on in a window that hides its keys gets the reason.
            if (keysHidden && Features.AdminNoticeDue(hook.Enabled, adminNoticeShown)) ShowAdminNotice();
            else Refresh();
        }

        void SetMethod(InputMethod m)
        {
            hook.Method = m;
            hook.Reset();
            SaveSettings();
            Refresh();
        }

        [MethodImpl(MethodImplOptions.NoInlining)]
        void EditShortcuts()
        {
            // In the key column the keys must stay as typed: "dd" is a key, not "đ".
            Action<bool> pause = delegate (bool on) { hook.Paused = on; hook.Reset(); };
            Dictionary<string, string> updated = ShortcutsEditorHost.Show(shortcuts, pause);
            hook.Paused = false;
            if (updated != null)
            {
                shortcuts = updated;
                hook.SetShortcuts(shortcuts);
                SaveShortcuts(shortcuts);
            }
        }

        void Refresh()
        {
            AddOrUpdateTray(false, null, null);
        }

        void AddOrUpdateTray(bool showBalloon, string balloonTitle, string balloonText)
        {
            if (hwnd == IntPtr.Zero) return;
            if (showBalloon) updateBalloon = false;
            var nid = new Native.NOTIFYICONDATA
            {
                cbSize = Marshal.SizeOf(typeof(Native.NOTIFYICONDATA)),
                hWnd = hwnd,
                uID = TrayIconId,
                uCallbackMessage = WM_APP_TRAY,
                hIcon = hook.Enabled ? iconOn : iconOff,
                szTip = (hook.Broken ? "vietype: không nhận được phím, hãy thoát và mở lại"
                    : !hook.Enabled ? "vietype: tắt (tiếng Anh)"
                    : keysHidden ? "vietype: không gõ được ở cửa sổ quyền Administrator"
                    : "vietype: tiếng Việt, " + (hook.Method == InputMethod.Telex ? "Telex" : "VNI"))
                    + (tablesFailed ? " (thiếu bảng từ)" : "")
                    + (updateOn && UpdateCheck.Newer(updateResult, UpdateCheck.ParseVersion(Program.Version)) ? string.Format(UpdateTip, UpdateCheck.Text(updateResult)) : ""),
                uFlags = Native.NIF_MESSAGE | Native.NIF_ICON | Native.NIF_TIP
            };
            if (showBalloon)
            {
                nid.uFlags |= Native.NIF_INFO;
                nid.szInfoTitle = balloonTitle;
                nid.szInfo = balloonText;
                nid.dwInfoFlags = Native.NIIF_INFO;
                nid.uTimeoutOrVersion = 5000;
            }
            if (trayAdded)
            {
                // A refused change means Explorer no longer has the icon.
                trayAdded = Native.Shell_NotifyIcon(Native.NIM_MODIFY, ref nid);
            }
            if (!trayAdded)
            {
                trayAdded = Native.Shell_NotifyIcon(Native.NIM_ADD, ref nid);
                // Explorer refuses the add when it still has the icon: it sends "TaskbarCreated"
                // on a change of the screen scale too. In v0.4.1 the icon then never changed again.
                if (!trayAdded) trayAdded = Native.Shell_NotifyIcon(Native.NIM_MODIFY, ref nid);
            }
            // Explorer can be too busy to answer, at sign-in above all. Try again for a minute.
            if (!trayAdded && !trayRetrying && !closing)
            {
                trayRetries = 0;
                trayRetrying = Native.SetTimer(hwnd, new UIntPtr(TrayRetryTimer), TrayRetryMs, IntPtr.Zero) != UIntPtr.Zero;
            }
        }

        void StopTrayRetry()
        {
            if (!trayRetrying) return;
            Native.KillTimer(hwnd, new UIntPtr(TrayRetryTimer));
            trayRetrying = false;
        }

        void RemoveTrayIcon()
        {
            StopTrayRetry();
            if (!trayAdded || hwnd == IntPtr.Zero) return;
            var nid = new Native.NOTIFYICONDATA
            {
                cbSize = Marshal.SizeOf(typeof(Native.NOTIFYICONDATA)),
                hWnd = hwnd,
                uID = TrayIconId
            };
            Native.Shell_NotifyIcon(Native.NIM_DELETE, ref nid);
            trayAdded = false;
        }

        // Renders a DPI-aware 32-bit ARGB rounded-square V/E tray icon with 4x4 supersampling
        // directly into a Win32 DIB icon resource, avoiding System.Drawing and gdiplus.dll.
        static IntPtr MakeIcon(bool on)
        {
            int size = Native.GetSystemMetrics(Native.SM_CXSMICON);
            if (size < 16) size = 16;
            if (size > 64) size = 64;

            int maskStride = ((size + 31) / 32) * 4;
            int headerSize = 40;
            int xorSize = size * size * 4;
            int andSize = maskStride * size;
            var buf = new byte[headerSize + xorSize + andSize];

            // BITMAPINFOHEADER (40 bytes)
            WriteInt32LE(buf, 0, headerSize);
            WriteInt32LE(buf, 4, size);
            WriteInt32LE(buf, 8, size * 2); // XOR + AND height
            buf[12] = 1;                    // biPlanes = 1
            buf[14] = 32;                   // biBitCount = 32 (BGRA)
            WriteInt32LE(buf, 20, xorSize);

            double bgR = on ? 218.0 : 90.0;
            double bgG = on ? 37.0 : 90.0;
            double bgB = on ? 29.0 : 90.0;
            double radius = 0.25;
            double inner = 0.5 - radius;
            double r2 = radius * radius;

            for (int py = 0; py < size; py++)
            {
                int rowOff = headerSize + (size - 1 - py) * size * 4; // DIB is bottom-up
                for (int px = 0; px < size; px++)
                {
                    int bgHits = 0, fgHits = 0;
                    for (int sy = 0; sy < 4; sy++)
                    {
                        double v = (py + (sy + 0.5) * 0.25) / size;
                        double dy = Math.Abs(v - 0.5) - inner;
                        if (dy < 0) dy = 0;
                        double dy2 = dy * dy;
                        for (int sx = 0; sx < 4; sx++)
                        {
                            double u = (px + (sx + 0.5) * 0.25) / size;
                            double dx = Math.Abs(u - 0.5) - inner;
                            if (dx < 0) dx = 0;
                            if (dx * dx + dy2 <= r2)
                            {
                                bgHits++;
                                if (on ? InLetterV(u, v) : InLetterE(u, v)) fgHits++;
                            }
                        }
                    }
                    if (bgHits == 0) continue;
                    double fgFrac = (double)fgHits / bgHits;
                    byte r = (byte)Math.Round(bgR + (255.0 - bgR) * fgFrac);
                    byte g = (byte)Math.Round(bgG + (255.0 - bgG) * fgFrac);
                    byte b = (byte)Math.Round(bgB + (255.0 - bgB) * fgFrac);
                    byte a = (byte)((bgHits * 255 + 8) / 16);
                    int o = rowOff + px * 4;
                    buf[o] = b;
                    buf[o + 1] = g;
                    buf[o + 2] = r;
                    buf[o + 3] = a;
                }
            }
            return Native.CreateIconFromResourceEx(buf, (uint)buf.Length, true, 0x00030000, size, size, 0);
        }

        static bool InLetterV(double u, double v)
        {
            if (v < 0.22 || v > 0.78) return false;
            double t = (v - 0.22) / 0.56;
            double xL = 0.265 + (0.50 - 0.265) * t;
            double xR = 0.735 - (0.735 - 0.50) * t;
            return Math.Abs(u - xL) <= 0.074 || Math.Abs(u - xR) <= 0.074;
        }

        static bool InLetterE(double u, double v)
        {
            if (u < 0.29 || v < 0.22 || v > 0.78) return false;
            if (u <= 0.425) return true;                                  // vertical stem
            if (u <= 0.725 && (v <= 0.34 || v >= 0.66)) return true;      // top and bottom bars
            if (u <= 0.675 && v >= 0.445 && v <= 0.555) return true;      // middle bar
            return false;
        }

        static void WriteInt32LE(byte[] buf, int off, int val)
        {
            buf[off] = (byte)val;
            buf[off + 1] = (byte)(val >> 8);
            buf[off + 2] = (byte)(val >> 16);
            buf[off + 3] = (byte)(val >> 24);
        }

        public static string GetExecutablePath()
        {
            var sb = new StringBuilder(1024);
            uint n = Native.GetModuleFileName(IntPtr.Zero, sb, (uint)sb.Capacity);
            return n > 0 ? sb.ToString(0, (int)n) : typeof(TrayApp).Assembly.Location;
        }

        void UpdateTick()
        {
            if (hook.Broken) return;
            long now = DateTime.UtcNow.Ticks;
            int next = UpdateCheck.Next(updateOn, updateNoticeShown, updateBusy, settled, now, updateLast);
            if (next == UpdateCheck.Wait) return;
            updateLast = now;
            if (next == UpdateCheck.Reset)
            {
                SaveUpdate();
                return;
            }
            if (next == UpdateCheck.Notice)
            {
                updateNoticeShown = true;
                SaveUpdate();
                AddOrUpdateTray(true, UpdateNoticeTitle, UpdateNoticeText);
                return;
            }
            SaveUpdate();
            StartUpdateCheck();
        }

        void StartUpdateCheck()
        {
            updateBusy = true;
            IntPtr w = hwnd;
            var t = new Thread((ThreadStart)delegate
            {
                int code = UpdateCheck.NoAnswer;
                try
                {
                    using (Process child = Process.Start(new ProcessStartInfo(ownExePath, UpdateCheck.ChildSwitch) { UseShellExecute = false, CreateNoWindow = true }))
                    {
                        updateChild = child;
                        if (child.WaitForExit(UpdateCheck.WaitMs)) code = child.ExitCode;
                        else child.Kill();
                    }
                }
                catch (Exception) { }
                updateChild = null;
                Native.PostMessage(w, WM_APP_UPDATE, IntPtr.Zero, new IntPtr(code));
            });
            t.IsBackground = true;
            t.Name = "vietype update check";
            t.Start();
        }

        void StopUpdateCheck()
        {
            Process child = updateChild;
            if (child == null) return;
            try { child.Kill(); }
            catch (Exception) { }
        }

        void UpdateAnswer(int code)
        {
            updateAsked = true;
            updateResult = UpdateCheck.IsVersion(code) ? code : UpdateCheck.NoAnswer;
            bool tell = UpdateCheck.Tell(updateResult, UpdateCheck.ParseVersion(Program.Version), updateTold);
            if (tell) updateTold = updateResult;
            SaveUpdate();
            if (!tell) { Refresh(); return; }
            AddOrUpdateTray(true, string.Format(UpdateNewTitle, UpdateCheck.Text(updateResult)),
                string.Format(UpdateNewText, Program.Version));
            updateBalloon = true;
        }

        void SaveUpdate()
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(SettingsKey))
                {
                    k.SetValue("UpdateCheck", updateOn ? 1 : 0, RegistryValueKind.DWord);
                    if (updateNoticeShown) k.SetValue("UpdateNotice", 1, RegistryValueKind.DWord);
                    if (updateLast > 0) k.SetValue("UpdateLast", updateLast, RegistryValueKind.QWord);
                    if (updateAsked) k.SetValue("UpdateResult", updateResult, RegistryValueKind.DWord);
                    if (updateTold != 0) k.SetValue("UpdateTold", updateTold, RegistryValueKind.DWord);
                }
            }
            catch (Exception) { } // as SaveSettings: the times then live in memory for this run
        }

        static void OpenReleases()
        {
            var t = new Thread((ThreadStart)delegate
            {
                try
                {
                    using (Process.Start(new ProcessStartInfo(UpdateCheck.ReleasesUrl) { UseShellExecute = true })) { }
                }
                catch (Exception) { }
            });
            t.IsBackground = true;
            t.SetApartmentState(ApartmentState.STA);
            t.Start();
        }

        void LoadUsage()
        {
            if (usageLoaded) return;
            usageLoaded = true;
            try
            {
                bool tooMany = false;
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(UsageKey, true))
                {
                    if (k == null) return;
                    tooMany = k.ValueCount > Usage.MaxValues;
                    if (!tooMany)
                        foreach (string name in k.GetValueNames())
                            if (k.GetValueKind(name) != RegistryValueKind.String ||
                                !usage.Load(name, k.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames) as string))
                                k.DeleteValue(name, false);
                }
                if (tooMany) Registry.CurrentUser.DeleteSubKeyTree(UsageKey, false);
            }
            catch (Exception) { }
        }

        void FlushUsage(bool always)
        {
            Composer c = hook.Composer;
            int words = unchecked(c.WordsEnded - seenWords), flips = unchecked(c.Flips - seenFlips);
            int restores = unchecked(c.Restores - seenRestores), switches = unchecked(toggles - seenToggles);
            bool changed = words != 0 || flips != 0 || restores != 0 || switches != 0;
            if (!changed && !always) return;
            seenWords = c.WordsEnded; seenFlips = c.Flips; seenRestores = c.Restores; seenToggles = toggles;
            LoadUsage();
            DateTime today = DateTime.Now.Date;
            if (changed) usage.Add(today, Program.Version, words, flips, switches, restores);
            List<string> gone = usage.Expire(today);
            string row = changed ? usage.Row(today) : null;
            if (row == null && gone.Count == 0) return;
            try
            {
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(UsageKey))
                {
                    if (row != null) k.SetValue(Usage.Name(today), row, RegistryValueKind.String);
                    foreach (string name in gone) k.DeleteValue(name, false);
                }
            }
            catch (Exception) { } // the counts are a convenience; typing still works
        }

        static bool CopyText(IntPtr owner, string text)
        {
            IntPtr mem = Native.GlobalAlloc(Native.GMEM_MOVEABLE, new UIntPtr((uint)((text.Length + 1) * 2)));
            if (mem == IntPtr.Zero) return false;
            IntPtr p = Native.GlobalLock(mem);
            if (p == IntPtr.Zero) { Native.GlobalFree(mem); return false; }
            Marshal.Copy(text.ToCharArray(), 0, p, text.Length);
            Marshal.WriteInt16(p, text.Length * 2, 0);
            Native.GlobalUnlock(mem);
            bool open = false;
            for (int i = 0; i < 5 && !open; i++)
            {
                open = Native.OpenClipboard(owner);
                if (!open) Thread.Sleep(20);
            }
            if (!open) { Native.GlobalFree(mem); return false; }
            bool ok = Native.EmptyClipboard() && Native.SetClipboardData(Native.CF_UNICODETEXT, mem) != IntPtr.Zero;
            Native.CloseClipboard();
            if (!ok) Native.GlobalFree(mem); // Windows owns the memory only after a set that worked
            return ok;
        }

        static string When(long ticks)
        {
            if (ticks <= 0 || ticks > DateTime.MaxValue.Ticks) return "?";
            return new DateTime(ticks, DateTimeKind.Utc).ToLocalTime()
                .ToString("dd/MM/yyyy HH:mm", System.Globalization.CultureInfo.InvariantCulture);
        }

        string AboutText()
        {
            return (tablesFailed ? "Lưu ý: " + TablesWarning + "\n\n" : "") +
                (hook.Removed > 0 ? "Từ lúc mở, Windows đã ngắt vietype khỏi bàn phím " + hook.Removed +
                    " lần và vietype đã tự nối lại.\n\n" : "") +
                "Gõ tiếng Việt bằng Telex hoặc VNI.\n\n" +
                "vietype không lưu phím bạn gõ và không gửi phím hay chữ bạn gõ đi đâu. Nó chỉ nhớ chữ đang gõ và " +
                "chữ vừa gõ xong, trong bộ nhớ, và bỏ đi khi bạn bấm chuột, bấm phím mũi tên hay đổi cửa sổ.\n\n" +
                "Kiểm tra bản mới: nhiều nhất mỗi ngày một lần, vietype hỏi GitHub (api.github.com) số phiên bản " +
                "mới nhất của vietype. Câu hỏi này giống hệt nhau ở mọi máy: không kèm phím, chữ, cài đặt hay mã " +
                "nhận dạng nào. GitHub thấy địa chỉ IP của máy bạn, như khi bạn mở một trang web. vietype không tự " +
                "tải và không tự cài gì. Muốn tắt, bấm chuột phải vào biểu tượng và bỏ chọn \"Tự kiểm tra bản mới\".\n" +
                UpdateCheck.Status(updateOn, updateAsked, updateResult, UpdateCheck.ParseVersion(Program.Version), When(updateLast)) + "\n\n" +
                "Số liệu sử dụng: mỗi ngày vietype đếm bốn con số: số chữ bạn gõ xong khi vietype đang bật, số lần " +
                "bạn bấm Shift hai lần để đổi chữ, số lần bạn bấm Ctrl+Shift, và số lần vietype tự trả lại phím đã " +
                "gõ. Đó chỉ là số đếm: không có phím, không có chữ, không có tên chương trình. Chúng nằm trên máy " +
                "này, trong registry ở HKCU\\Software\\vietype\\Usage, được giữ 30 ngày, và vietype không gửi chúng " +
                "đi đâu. Nút \"Chép số liệu\" chép các con số này vào bảng tạm (clipboard) để bạn dán vào tin nhắn, " +
                "nếu bạn muốn gửi cho người làm vietype.\n" +
                usage.Total() + "\n\n" +
                "Khi gặp lỗi, vietype ghi một báo cáo vào file crash.txt trong thư mục " +
                "%LOCALAPPDATA%\\vietype. Báo cáo chỉ có tên lỗi, vị trí lỗi trong mã nguồn, phiên bản " +
                "vietype và phiên bản Windows. Nó không chứa phím hay chữ bạn gõ, và vietype không gửi " +
                "nó đi đâu.\n\n" +
                "Trong ô mật khẩu, vietype để nguyên phím bạn gõ và không nhớ gì. Nó nhận ra ô mật " +
                "khẩu của Windows và của trình duyệt (Chrome, Edge, Cốc Cốc, Firefox) bằng cách hỏi " +
                "Windows một câu có hoặc không; nó không bao giờ đọc chữ trong ô. Nếu một chương " +
                "trình không trả lời, hãy tắt tiếng Việt (Ctrl+Shift) trước khi gõ mật khẩu.\n\n" +
                "Cài đặt, trạng thái theo ứng dụng, bảng gõ tắt và số liệu sử dụng nằm trong registry ở HKCU\\Software\\vietype.\n\n" +
                "Bảng tần suất từ tiếng Anh và tiếng Việt lấy từ wordfreq của Robyn Speer " +
                "(github.com/rspeer/wordfreq), giấy phép CC BY-SA 4.0. Danh sách từ ghép tiếng Việt " +
                "lấy từ Wiktionary tiếng Anh (en.wiktionary.org, qua kaikki.org), giấy phép CC BY-SA 4.0.";
        }

        void ShowAbout()
        {
            FlushUsage(true);
            bool newer = updateOn && UpdateCheck.Newer(updateResult, UpdateCheck.ParseVersion(Program.Version));
            int button = AboutBox(AboutText(), newer);
            if (button == AboutOpen) OpenReleases();
            else if (button == AboutCopy)
            {
                string summary = usage.Summary(Program.Version);
                Native.MessageBox(IntPtr.Zero, CopyText(hwnd, summary) ? string.Format(CopiedText, summary) : CopyFailedText,
                    "vietype", Native.MB_OK | Native.MB_ICONINFORMATION);
            }
        }

        int AboutBox(string text, bool withOpen)
        {
            string[] labels = withOpen ? new[] { "Mở trang tải về", "Chép số liệu", "Đóng" } : new[] { "Chép số liệu", "Đóng" };
            int[] ids = withOpen ? new[] { AboutOpen, AboutCopy, Native.IDCANCEL } : new[] { AboutCopy, Native.IDCANCEL };
            int size = 4 + IntPtr.Size;
            IntPtr buttons = Marshal.AllocHGlobal(size * labels.Length);
            var texts = new IntPtr[labels.Length];
            try
            {
                for (int i = 0; i < labels.Length; i++)
                {
                    texts[i] = Marshal.StringToHGlobalUni(labels[i]);
                    Marshal.WriteInt32(buttons, i * size, ids[i]);
                    Marshal.WriteIntPtr(buttons, i * size + 4, texts[i]);
                }
                var config = new Native.TASKDIALOGCONFIG
                {
                    cbSize = (uint)Marshal.SizeOf(typeof(Native.TASKDIALOGCONFIG)),
                    dwFlags = Native.TDF_ALLOW_DIALOG_CANCELLATION,
                    pszWindowTitle = "Giới thiệu vietype",
                    hMainIcon = new IntPtr(65533), // TD_INFORMATION_ICON
                    pszMainInstruction = "vietype " + Program.Version,
                    pszContent = text,
                    cButtons = (uint)labels.Length,
                    pButtons = buttons,
                    nDefaultButton = Native.IDCANCEL,
                    cxWidth = 420
                };
                int button;
                if (Native.TaskDialogIndirect(ref config, out button, IntPtr.Zero, IntPtr.Zero) == 0) return button;
            }
            catch (EntryPointNotFoundException) { }
            finally
            {
                foreach (IntPtr t in texts) if (t != IntPtr.Zero) Marshal.FreeHGlobal(t);
                Marshal.FreeHGlobal(buttons);
            }
            Native.MessageBox(IntPtr.Zero, "vietype " + Program.Version + "\n\n" + text, "Giới thiệu vietype",
                Native.MB_OK | Native.MB_ICONINFORMATION);
            return Native.IDCANCEL;
        }

        static bool ReadBool(RegistryKey k, string name, bool fallback)
        {
            object v = k.GetValue(name);
            return v is int ? ((int)v != 0) : fallback;
        }

        void LoadSettings()
        {
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(SettingsKey))
            {
                if (k == null) return;
                hook.Enabled = ReadBool(k, "Enabled", true);
                hook.Method = (k.GetValue("Method") as string) == "vni" ? InputMethod.Vni : InputMethod.Telex;
                hook.NewStyle = ReadBool(k, "NewStyle", false);
                hook.AutoDetect = ReadBool(k, "AutoRestore", true);
                hook.FlipKeyEnabled = ReadBool(k, "FlipKey", true);
                appMemory.Enabled = ReadBool(k, "PerApp", true);
                hook.ShortcutsEnabled = ReadBool(k, "ShortcutsEnabled", true);
                hook.PasswordCheck = ReadBool(k, "PasswordCheck", true);
                adminNoticeShown = ReadBool(k, "AdminNotice", false);
                updateOn = ReadBool(k, "UpdateCheck", true);
                updateNoticeShown = ReadBool(k, "UpdateNotice", false);
                object last = k.GetValue("UpdateLast");
                updateLast = last is long ? (long)last : 0;
                object result = k.GetValue("UpdateResult");
                updateAsked = result is int;
                updateResult = updateAsked && UpdateCheck.IsVersion((int)result) ? (int)result : UpdateCheck.NoAnswer;
                object told = k.GetValue("UpdateTold");
                updateTold = told is int ? (int)told : 0;
            }
        }

        void SaveSettings()
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(SettingsKey))
                {
                    k.SetValue("Enabled", hook.Enabled ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("Method", hook.Method == InputMethod.Vni ? "vni" : "telex");
                    k.SetValue("NewStyle", hook.NewStyle ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("AutoRestore", hook.AutoDetect ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("FlipKey", hook.FlipKeyEnabled ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("PerApp", appMemory.Enabled ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("ShortcutsEnabled", hook.ShortcutsEnabled ? 1 : 0, RegistryValueKind.DWord);
                    k.SetValue("PasswordCheck", hook.PasswordCheck ? 1 : 0, RegistryValueKind.DWord);
                }
            }
            catch (Exception) { } // settings are a convenience; typing still works
        }

        void LoadAppStates()
        {
            var saved = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(AppsKey))
            {
                if (k != null)
                {
                    foreach (string name in k.GetValueNames())
                    {
                        if (string.IsNullOrEmpty(name)) continue;
                        object v = k.GetValue(name);
                        if (v is int) saved[name] = (int)v != 0;
                    }
                }
            }
            appMemory.Load(saved);
        }

        void SaveAppState(string exeName, bool on)
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(AppsKey))
                    k.SetValue(exeName, on ? 1 : 0, RegistryValueKind.DWord);
            }
            catch (Exception) { }
        }

        static bool IsElevated()
        {
            try
            {
                using (var id = System.Security.Principal.WindowsIdentity.GetCurrent())
                    return new System.Security.Principal.WindowsPrincipal(id)
                        .IsInRole(System.Security.Principal.WindowsBuiltInRole.Administrator);
            }
            catch (Exception) { return false; }
        }

        void LoadShortcuts()
        {
            if (elevated)
            {
                shortcuts = Features.DefaultShortcuts();
                hook.SetShortcuts(shortcuts);
                return;
            }
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(ShortcutsKey))
            {
                if (k == null)
                {
                    shortcuts = Features.DefaultShortcuts();
                    hook.SetShortcuts(shortcuts);
                    SaveShortcuts(shortcuts);
                    return;
                }
                var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (string name in k.GetValueNames())
                {
                    if (!Features.IsShortcutKey(name)) continue;
                    string val = Features.CleanExpansion(k.GetValue(name) as string);
                    if (val.Length > 0) map[name] = val;
                    if (map.Count >= Features.MaxShortcuts) break;
                }
                shortcuts = map;
                hook.SetShortcuts(shortcuts);
            }
        }

        void SaveShortcuts(IDictionary<string, string> map)
        {
            try
            {
                Registry.CurrentUser.DeleteSubKeyTree(ShortcutsKey, false);
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(ShortcutsKey))
                {
                    foreach (KeyValuePair<string, string> kv in map)
                        k.SetValue(kv.Key, kv.Value, RegistryValueKind.String);
                }
            }
            catch (Exception) { }
        }

        static string StartupPath()
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.OpenSubKey(RunKey))
                    return k == null ? null : k.GetValue("vietype") as string;
            }
            catch (Exception) { return null; }
        }

        void SetStartup(bool on)
        {
            try
            {
                using (RegistryKey k = Registry.CurrentUser.CreateSubKey(RunKey))
                {
                    if (on) k.SetValue("vietype", "\"" + ownExePath + "\"");
                    else k.DeleteValue("vietype", false);
                }
                startupChecked = on;
            }
            catch (Exception ex)
            {
                Native.MessageBox(IntPtr.Zero, "Không đổi được cài đặt khởi động: " + ex.Message, "vietype", Native.MB_OK);
            }
        }

        public void Dispose()
        {
            closing = true;
            StopUpdateCheck();
            try { FlushUsage(false); }
            catch (Exception) { }
            if (hwnd != IntPtr.Zero) Native.KillTimer(hwnd, new UIntPtr(HookTimer));
            if (winEventHook != IntPtr.Zero) { Native.UnhookWinEvent(winEventHook); winEventHook = IntPtr.Zero; }
            hook.Dispose();
            RemoveTrayIcon();
            if (hwnd != IntPtr.Zero) { Native.DestroyWindow(hwnd); hwnd = IntPtr.Zero; }
            Native.UnregisterClass(WindowClassName, hInstance);
            if (iconOn != IntPtr.Zero) { Native.DestroyIcon(iconOn); iconOn = IntPtr.Zero; }
            if (iconOff != IntPtr.Zero) { Native.DestroyIcon(iconOff); iconOff = IntPtr.Zero; }
        }
    }
}
