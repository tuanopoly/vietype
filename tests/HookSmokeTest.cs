// End-to-end check: run build\vietype.exe first, then this. It opens a text box,
// types key presses into it with SendInput and checks what vietype turned them into.
// It stops at once if its window loses focus, so keys never reach another window.

using System;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

static class HookSmokeTest
{
    [StructLayout(LayoutKind.Sequential)]
    struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)]
    struct InputUnion { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)]
    struct INPUT { public uint type; public InputUnion u; }

    [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);

    static Form form;
    static TextBox box;
    static int failures;

    static void Key(ushort vk, bool up)
    {
        if (GetForegroundWindow() != form.Handle) throw new Exception("lost focus, stopped typing");
        var i = new INPUT { type = 1 };
        i.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u };
        SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT)));
        for (int n = 0; n < 4; n++) { Thread.Sleep(5); Application.DoEvents(); }
    }

    static void Tap(ushort vk) { Key(vk, false); Key(vk, true); }

    // Letters, digits, space; '<' is Backspace; '~' is Escape; '^' is a clean Ctrl+Shift press.
    static void TypeKeys(string keys)
    {
        foreach (char c in keys)
        {
            if (c == '<') Tap(0x08);
            else if (c == '~') Tap(0x1B);
            else if (c == ' ') Tap(0x20);
            else if (c == '^') { Key(0x11, false); Key(0x10, false); Key(0x10, true); Key(0x11, true); }
            else if (char.IsUpper(c)) { Key(0x10, false); Tap((ushort)c); Key(0x10, true); }
            else Tap((ushort)char.ToUpperInvariant(c));
        }
        for (int n = 0; n < 20; n++) { Thread.Sleep(10); Application.DoEvents(); }
    }

    static void Case(string keys, string expected)
    {
        TypeKeys("~"); // Escape ends the word left over from the last case
        box.Text = "";
        TypeKeys(keys);
        bool ok = box.Text == expected;
        if (!ok) failures++;
        Console.WriteLine("{0} \"{1}\" -> \"{2}\"{3}", ok ? "ok  " : "FAIL", keys, box.Text,
            ok ? "" : " (expected \"" + expected + "\")");
    }

    [STAThread]
    static int Main()
    {
        Console.OutputEncoding = System.Text.Encoding.UTF8;
        form = new Form { Text = "vietype smoke test", Width = 500, Height = 120, TopMost = true };
        box = new TextBox { Dock = DockStyle.Fill, Font = new System.Drawing.Font("Segoe UI", 14) };
        form.Controls.Add(box);
        int result = 2;
        form.Shown += delegate
        {
            try
            {
                SetForegroundWindow(form.Handle);
                form.Activate();
                box.Focus();
                for (int n = 0; n < 30; n++) { Thread.Sleep(10); Application.DoEvents(); }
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
                Case("ko ", "không ");
                Case("dc bn ", "được bạn ");
                Case("dc banj ", "được bạn ");
                result = failures == 0 ? 0 : 1;
                Console.WriteLine(failures == 0 ? "all passed" : failures + " failed");
            }
            catch (Exception ex)
            {
                Console.WriteLine("STOPPED: " + ex.Message);
            }
            form.Close();
        };
        Application.Run(form);
        return result;
    }
}
