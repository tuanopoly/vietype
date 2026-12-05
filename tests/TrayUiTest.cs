// Opens the tray menu and the windows of a built vietype.exe and saves a picture of each one,
// so a person can look at them. It also checks that each one opens and closes.
// It sends no keys to other programs: the menu is driven with messages posted to vietype's own
// window. It changes no setting: it only opens "Giới thiệu" and "Sửa gõ tắt..." and closes them,
// starts a second copy to see the "already running" message, and chooses "Thoát".
// Usage: tray-ui-test.exe <vietype.exe> <folder for the pictures>
// Stop vietype first. tests\live.ps1 tray does that and starts it again.

using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

static class TrayUiTest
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
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr h);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int l, t, r, b; }

    const uint WM_CLOSE = 0x10, WM_KEYDOWN = 0x100, WM_APP_TRAY = 0x8001, WM_RBUTTONUP = 0x205;
    const int VK_UP = 0x26, VK_RETURN = 0x0D;

    static int failures;
    static string outDir;

    static void Check(bool ok, string what)
    {
        if (!ok) failures++;
        Console.WriteLine((ok ? "ok   " : "FAIL ") + what);
    }

    static string ClassOf(IntPtr h) { var s = new StringBuilder(128); GetClassName(h, s, s.Capacity); return s.ToString(); }
    static string TitleOf(IntPtr h) { var s = new StringBuilder(256); GetWindowText(h, s, s.Capacity); return s.ToString(); }

    // The first visible top-level window of the process with this class, and this title when one is given.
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

    // Draws the window into a picture. It asks the window to paint itself, so nothing else
    // on the screen gets into the picture.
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
                try { PrintWindow(h, dc, 2); } // 2: PW_RENDERFULLCONTENT
                finally { g.ReleaseHdc(dc); }
            }
            int colors = 0;
            int first = bmp.GetPixel(w / 2, ht / 2).ToArgb();
            for (int y = 2; y < ht; y += 5)
                for (int x = 2; x < w; x += 5)
                    if (bmp.GetPixel(x, y).ToArgb() != first) colors++;
            bmp.Save(Path.Combine(outDir, name + ".png"), ImageFormat.Png);
            Console.WriteLine("     {0}.png, {1} x {2} px", name, w, ht);
            return colors > 20; // an empty picture has one colour
        }
    }

    static void OpenMenu(IntPtr tray)
    {
        PostMessage(tray, WM_APP_TRAY, IntPtr.Zero, new IntPtr(WM_RBUTTONUP));
    }

    // Moves up from the bottom of the menu and chooses that item.
    static void Choose(IntPtr tray, int upFromBottom)
    {
        for (int i = 0; i < upFromBottom; i++)
        {
            PostMessage(tray, WM_KEYDOWN, new IntPtr(VK_UP), IntPtr.Zero);
            Thread.Sleep(80);
        }
        PostMessage(tray, WM_KEYDOWN, new IntPtr(VK_RETURN), IntPtr.Zero);
    }

    static bool ChildInside(IntPtr parent, string text)
    {
        RECT outer;
        GetWindowRect(parent, out outer);
        bool inside = false;
        EnumChildWindows(parent, delegate (IntPtr h, IntPtr l)
        {
            if (TitleOf(h) != text) return true;
            RECT r;
            GetWindowRect(h, out r);
            inside = IsWindowVisible(h) && r.l >= outer.l && r.r <= outer.r && r.t >= outer.t && r.b <= outer.b;
            return false;
        }, IntPtr.Zero);
        return inside;
    }

    static double PrivateMB(Process p) { p.Refresh(); return p.PrivateMemorySize64 / 1048576.0; }

    static void Icons(string exe)
    {
        Assembly asm = Assembly.LoadFile(exe);
        MethodInfo make = asm.GetType("Vietype.TrayApp").GetMethod("MakeIcon", BindingFlags.Static | BindingFlags.NonPublic);
        const int scale = 8;
        using (var sheet = new Bitmap(4 * 40 * scale / 2, 40 * scale / 2 + 64, PixelFormat.Format32bppArgb))
        using (Graphics g = Graphics.FromImage(sheet))
        {
            g.InterpolationMode = InterpolationMode.NearestNeighbor;
            g.PixelOffsetMode = PixelOffsetMode.Half;
            int x = 0, size = 0;
            foreach (Color back in new[] { Color.FromArgb(32, 32, 32), Color.FromArgb(243, 243, 243) })
            {
                foreach (bool on in new[] { true, false })
                {
                    IntPtr h = (IntPtr)make.Invoke(null, new object[] { on });
                    Check(h != IntPtr.Zero, "icon for " + (on ? "Vietnamese on" : "Vietnamese off"));
                    if (h == IntPtr.Zero) continue;
                    using (Icon icon = Icon.FromHandle(h))
                    using (Bitmap small = icon.ToBitmap())
                    {
                        size = small.Width;
                        using (var brush = new SolidBrush(back))
                            g.FillRectangle(brush, x, 0, 160, sheet.Height);
                        g.DrawImage(small, new Rectangle(x + 16, 16, 128, 128));           // enlarged
                        g.InterpolationMode = InterpolationMode.NearestNeighbor;
                        g.DrawImage(small, new Rectangle(x + 16 + 48, 160, size, size));    // real size
                    }
                    DestroyIcon(h);
                    x += 160;
                }
            }
            sheet.Save(Path.Combine(outDir, "icons.png"), ImageFormat.Png);
            Console.WriteLine("     icons.png, each icon is {0} x {0} px", size);
        }
    }

    [STAThread]
    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length < 2) { Console.WriteLine("usage: tray-ui-test.exe <vietype.exe> <folder for the pictures>"); return 2; }
        if (Process.GetProcessesByName("vietype").Length > 0) { Console.WriteLine("Stop vietype first. tests\\live.ps1 stops it and starts it again afterwards."); return 2; }
        string exe = Path.GetFullPath(args[0]);
        outDir = Path.GetFullPath(args[1]);
        Directory.CreateDirectory(outDir);

        Icons(exe);

        Process app = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
        try
        {
            IntPtr tray = WaitFor(app.Id, "VietypeTrayMessageWindow", null, false, 10000);
            Check(tray != IntPtr.Zero, "the app started and made its message window");
            if (tray == IntPtr.Zero) return 1;
            Thread.Sleep(3000);
            double atStart = PrivateMB(app);
            Console.WriteLine("     private memory 3 s after the start: {0:F2} MB, {1} bit process", atStart,
                Is32Bit(app) ? 32 : 64);

            // The menu
            OpenMenu(tray);
            IntPtr menu = WaitFor(app.Id, "#32768", null, true, 3000);
            Check(menu != IntPtr.Zero, "a right click opens the menu");
            if (menu != IntPtr.Zero)
            {
                Thread.Sleep(300);
                Check(Shot(menu, "menu"), "picture of the menu");
            }

            // Giới thiệu: second item from the bottom
            Choose(tray, 2);
            IntPtr about = WaitFor(app.Id, "#32770", "Giới thiệu vietype", true, 3000);
            Check(about != IntPtr.Zero, "\"Giới thiệu\" opens its window");
            if (about != IntPtr.Zero)
            {
                Thread.Sleep(400);
                Check(Shot(about, "about"), "picture of \"Giới thiệu\"");
                PostMessage(about, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
                Check(WaitGone(about, 3000), "\"Giới thiệu\" closes");
            }
            else if (menu != IntPtr.Zero) PostMessage(tray, 0x1F, IntPtr.Zero, IntPtr.Zero); // WM_CANCELMODE

            // Sửa gõ tắt...: fourth item from the bottom
            Thread.Sleep(300);
            OpenMenu(tray);
            menu = WaitFor(app.Id, "#32768", null, true, 3000);
            Check(menu != IntPtr.Zero, "the menu opens a second time");
            Thread.Sleep(200);
            Choose(tray, 4);
            IntPtr editor = IntPtr.Zero;
            var sw = Stopwatch.StartNew();
            while (editor == IntPtr.Zero && sw.ElapsedMilliseconds < 8000)
            {
                EnumWindows(delegate (IntPtr h, IntPtr l)
                {
                    uint p;
                    GetWindowThreadProcessId(h, out p);
                    if (p == (uint)app.Id && IsWindowVisible(h) && TitleOf(h) == "Sửa gõ tắt") { editor = h; return false; }
                    return true;
                }, IntPtr.Zero);
                Thread.Sleep(50);
            }
            Check(editor != IntPtr.Zero, "\"Sửa gõ tắt...\" opens the shortcut editor");
            if (editor != IntPtr.Zero)
            {
                Thread.Sleep(800);
                Check(Shot(editor, "shortcuts"), "picture of the shortcut editor");
                // Until v0.4.0 the two buttons on the right were outside the window.
                foreach (string label in new[] { "Lưu", "Hủy", "Xóa dòng" })
                    Check(ChildInside(editor, label), "the button \"" + label + "\" is inside the editor window");
                Console.WriteLine("     private memory with the editor open: {0:F2} MB", PrivateMB(app));
                PostMessage(editor, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
                Check(WaitGone(editor, 3000), "the shortcut editor closes");
                Thread.Sleep(1500);
                Console.WriteLine("     private memory after the editor closed: {0:F2} MB", PrivateMB(app));
            }

            // A second copy says that vietype is running already
            Process second = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
            IntPtr box = WaitFor(second.Id, "#32770", "vietype", true, 8000);
            Check(box != IntPtr.Zero, "a second copy shows the \"already running\" message");
            if (box != IntPtr.Zero)
            {
                Thread.Sleep(400);
                Check(Shot(box, "already-running"), "picture of the message");
                PostMessage(box, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
            }
            Check(second.WaitForExit(4000), "the second copy ends after its message");
            if (!second.HasExited) second.Kill();
            Check(!app.HasExited, "the first copy is still running");

            // Thoát: last item
            Thread.Sleep(300);
            OpenMenu(tray);
            menu = WaitFor(app.Id, "#32768", null, true, 3000);
            Thread.Sleep(200);
            Choose(tray, 1);
            Check(app.WaitForExit(5000), "\"Thoát\" ends the app");
            if (app.HasExited) Check(app.ExitCode == 0, "exit code 0");

            // A request to close, as "taskkill" without /f sends it, must end the app too.
            // In v0.4.1 it destroyed the window and left the app running with its hook.
            Process again = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
            try
            {
                IntPtr tray2 = WaitFor(again.Id, "VietypeTrayMessageWindow", null, false, 10000);
                Check(tray2 != IntPtr.Zero, "the app starts again");
                Thread.Sleep(1500);
                PostMessage(tray2, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
                Check(again.WaitForExit(5000), "a request to close ends the app");
                if (again.HasExited) Check(again.ExitCode == 0, "exit code 0 after a request to close");
            }
            finally
            {
                if (!again.HasExited) again.Kill();
            }
            Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
        }
        finally
        {
            if (!app.HasExited) app.Kill();
        }
        return failures == 0 ? 0 : 1;
    }

    [DllImport("kernel32.dll")] static extern bool IsWow64Process(IntPtr process, out bool wow64);
    static bool Is32Bit(Process p)
    {
        bool wow;
        return IsWow64Process(p.Handle, out wow) && wow;
    }
}
