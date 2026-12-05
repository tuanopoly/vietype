// The report that the app writes after an error it did not expect (roadmap R2). This is the
// only file of the app that writes to disk, and it writes one file:
// %LOCALAPPDATA%\vietype\crash.txt, at most 6,000 characters, replaced by the next report.
//
// The report must hold nothing the user typed (decision D2), so it is built from names and
// numbers only: the type of the error, the methods on its stack with an offset each, the
// app's version, the Windows version, the time and how long the app ran. It never reads the
// text of the error (the "Message"), because that text can quote a value, a path or a
// registry name. It takes no text from its callers apart from the version. Every name goes
// through Clean, which lets through only the characters a .NET name is made of, and the file
// is written as ASCII, so a Vietnamese letter cannot reach the disk at all.
// tests\source-rules.ps1 holds this file to that, and tests\CrashReportTests.cs builds
// reports from errors whose texts carry a marked word and looks for the mark.

using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Text;

namespace Vietype
{
    public static class CrashReport
    {
        // Where the error was caught.
        public const int AtStart = 0, OnUiThread = 1, OnOtherThread = 2, InTask = 3, InCommand = 4, InDialog = 5, InHook = 6;
        static readonly string[] Places = { "start", "ui thread", "another thread", "task", "menu command", "shortcut editor", "hook" };

        public const int MaxFrames = 40, MaxCauses = 3, MaxChars = 6000, MaxName = 160;

        public static readonly string Folder =
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "vietype");
        public static readonly string FilePath = Path.Combine(Folder, "crash.txt");

        // Writes the report and returns its path, or null when it could not be written.
        public static string Save(Exception error, int place, bool ends, string version, long ranMs)
        {
            try
            {
                Directory.CreateDirectory(Folder);
                File.WriteAllText(FilePath, Build(error, place, ends, version, ranMs), Encoding.ASCII);
                return FilePath;
            }
            catch (Exception) { return null; }
        }

        public static string Build(Exception error, int place, bool ends, string version, long ranMs)
        {
            var sb = new StringBuilder(1024);
            sb.Append("vietype crash report\r\n");
            sb.Append("version: ").Append(Clean(version)).Append("\r\n");
            sb.Append("windows: ").Append(Environment.OSVersion.Version.ToString(4))
              .Append(Environment.Is64BitOperatingSystem ? ", 64-bit, " : ", 32-bit, ")
              .Append(IntPtr.Size * 8).Append("-bit process\r\n");
            DateTime t = DateTime.UtcNow;
            sb.Append("time: ").Append(t.Year).Append('-').Append(Two(t.Month)).Append('-').Append(Two(t.Day))
              .Append(' ').Append(Two(t.Hour)).Append(':').Append(Two(t.Minute)).Append(':').Append(Two(t.Second)).Append(" UTC\r\n");
            // Numbers go through Number: the current culture could write a minus sign outside ASCII.
            sb.Append("ran: ").Append(Number(ranMs < 0 ? 0 : ranMs / 1000)).Append(" s\r\n");
            sb.Append("where: ").Append(place >= 0 && place < Places.Length ? Places[place] : "unknown").Append("\r\n");
            sb.Append("ends the app: ").Append(ends ? "yes" : "no").Append("\r\n");
            Exception e = error;
            for (int depth = 0; e != null && depth <= MaxCauses; depth++)
            {
                sb.Append(depth == 0 ? "error: " : "caused by: ").Append(Clean(e.GetType().FullName));
                sb.Append(", code 0x").Append(e.HResult.ToString("x8"));
                var win = e as System.ComponentModel.Win32Exception;
                if (win != null) sb.Append(", win32 ").Append(Number(win.NativeErrorCode));
                sb.Append("\r\n");
                Frames(sb, e);
                e = e.InnerException;
            }
            if (error == null) sb.Append("error: none given\r\n");
            if (sb.Length > MaxChars)
            {
                sb.Length = MaxChars;
                if (sb[sb.Length - 1] == '\r') sb.Length--; // no lone CR where a line end was cut
                sb.Append("\r\n(cut)\r\n");
            }
            return sb.ToString();
        }

        // One line per method on the stack: its type, its name and the offset in its code.
        // No argument values exist in a stack trace, and no file names without a .pdb file,
        // which the app does not ship. Neither is asked for here.
        static void Frames(StringBuilder sb, Exception e)
        {
            StackFrame[] frames;
            try { frames = new StackTrace(e, false).GetFrames(); }
            catch (Exception) { frames = null; }
            if (frames == null) { sb.Append("  (no stack)\r\n"); return; }
            for (int i = 0; i < frames.Length && i < MaxFrames; i++)
            {
                MethodBase m = frames[i].GetMethod();
                if (m == null) { sb.Append("  at ?\r\n"); continue; }
                sb.Append("  at ");
                if (m.DeclaringType != null) sb.Append(Clean(m.DeclaringType.FullName)).Append('.');
                sb.Append(Clean(m.Name));
                int offset = frames[i].GetILOffset();
                if (offset >= 0) sb.Append(" +0x").Append(offset.ToString("x"));
                sb.Append("\r\n");
            }
            if (frames.Length > MaxFrames) sb.Append("  (").Append(frames.Length - MaxFrames).Append(" more)\r\n");
        }

        static string Two(int n) { return (n < 10 ? "0" : "") + Number(n); }

        static string Number(long n) { return n.ToString(System.Globalization.CultureInfo.InvariantCulture); }

        // Lets through the characters of a .NET type or method name and nothing else: no
        // space, no quote, no letter outside ASCII. A constructed generic type lists its
        // type arguments after "[", with spaces; the name is cut there.
        public static string Clean(string name)
        {
            if (name == null) return "?";
            int cut = name.IndexOf('[');
            if (cut >= 0) name = name.Substring(0, cut);
            if (name.Length > MaxName) name = name.Substring(0, MaxName);
            var sb = new StringBuilder(name.Length);
            foreach (char c in name)
            {
                bool ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
                    c == '.' || c == '_' || c == '+' || c == '<' || c == '>' || c == '`' || c == '-' || c == '$' || c == '|' || c == ',';
                sb.Append(ok ? c : '?');
            }
            return sb.ToString();
        }
    }
}
