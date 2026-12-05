// Scores the M1 locked half through the Composer (counts only) and runs the M1 data check.
// Build and run with eval\run-locked.cmd.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Security.Cryptography;
using System.Text;
using Vietype;

static class Locked
{
    const string DefaultTuningPath = @"eval\m1\tuning.tsv";
    const string DefaultLockedPath = @"eval\m1\locked.tsv.gz";
    const string DefaultScoresPath = @"eval\m1\scores.tsv";
    const string ScoresHeader = "set\tversion\tdate\tcommit\tdata\twords\twrong\tpct\tvi\tvi+en\ten\ten+vi\tinserted\tinserted_unseen\tnot_aligned\tnote";

    static void PrintUsage()
    {
        Console.WriteLine("Usage:");
        Console.WriteLine("  eval\\run-locked.cmd --check");
        Console.WriteLine("  eval\\run-locked.cmd <version> [source folder] [--again \"reason\"]");
    }

    static List<string> ReadGzipLines(string path)
    {
        var lines = new List<string>();
        using (var fs = File.OpenRead(path))
        using (var gz = new GZipStream(fs, CompressionMode.Decompress))
        using (var sr = new StreamReader(gz, Encoding.UTF8))
        {
            string line;
            while ((line = sr.ReadLine()) != null)
                lines.Add(line);
        }
        return lines;
    }

    static bool RunGit(string arguments, out string stdout, out string stderr)
    {
        var err = new StringBuilder();
        var psi = new ProcessStartInfo("git", arguments)
        {
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
        };
        using (var p = Process.Start(psi))
        {
            p.ErrorDataReceived += delegate(object sender, DataReceivedEventArgs e)
            {
                if (e.Data != null) err.AppendLine(e.Data);
            };
            p.BeginErrorReadLine();
            stdout = p.StandardOutput.ReadToEnd();
            p.WaitForExit();
            stderr = err.ToString();
            return p.ExitCode == 0;
        }
    }

    static bool IsSafeGitRefToken(string s)
    {
        if (string.IsNullOrEmpty(s)) return false;
        for (int i = 0; i < s.Length; i++)
        {
            char c = s[i];
            if (char.IsWhiteSpace(c) || c == '"' || c == '\'' || c == '\\')
                return false;
        }
        return true;
    }

    static void RecordFailure(ref int fails, string msg)
    {
        fails++;
        if (fails <= 30) Console.WriteLine("FAIL " + msg);
    }

    static int RunCheck(string tuningPath, string lockedPath)
    {
        int fails = 0;

        if (!File.Exists(tuningPath))
        {
            RecordFailure(ref fails, tuningPath + ": file not found");
            return 1;
        }
        if (!File.Exists(lockedPath))
        {
            RecordFailure(ref fails, lockedPath + ": file not found");
            return 1;
        }

        string[] tuningLines = File.ReadAllLines(tuningPath, Encoding.UTF8);
        List<string> lockedLines;
        try
        {
            lockedLines = ReadGzipLines(lockedPath);
        }
        catch (Exception ex)
        {
            RecordFailure(ref fails, lockedPath + ": unable to decompress (" + ex.GetType().Name + ")");
            return 1;
        }

        if (tuningLines.Length == 0)
            RecordFailure(ref fails, "tuning.tsv: file has no rows");
        if (lockedLines.Count == 0)
            RecordFailure(ref fails, "locked.tsv.gz: file has no rows");

        var tuningH = new HashSet<string>(StringComparer.Ordinal);
        var lockedH = new HashSet<string>(StringComparer.Ordinal);

        using (SHA256 sha = MixedSet.CreateSha256())
        {
            for (int i = 0; i < tuningLines.Length; i++)
            {
                int lineNo = i + 1;
                MixedSet.Row row;
                try
                {
                    row = MixedSet.ParseRow(tuningLines[i], "tuning.tsv", lineNo, sha);
                }
                catch (InvalidDataException ex)
                {
                    RecordFailure(ref fails, ex.Message);
                    continue;
                }

                if ((row.FirstByte & 1) != 0)
                    RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                        "tuning.tsv:{0} ({1}): expected even first byte, got 0x{2:x2}", lineNo, row.H, row.FirstByte));

                if (!tuningH.Add(row.H))
                    RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                        "tuning.tsv:{0} ({1}): duplicate h", lineNo, row.H));

                if (row.KindIndex == 0 || row.KindIndex == 2)
                {
                    string expected = MixedSet.Hex12(MixedSet.Sha256Utf8(sha, MixedSet.Key(row.Text)));
                    if (!string.Equals(expected, row.H.Substring(0, 12), StringComparison.Ordinal))
                        RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                            "tuning.tsv:{0} ({1}): text hash {2} does not match h", lineNo, row.H, expected));
                }

                if (row.SpanCount > 0 && row.SpanUnseen)
                    RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                        "tuning.tsv:{0} ({1}): tuning span uses a locked-only word", lineNo, row.H));
            }

            for (int i = 0; i < lockedLines.Count; i++)
            {
                int lineNo = i + 1;
                MixedSet.Row row;
                try
                {
                    row = MixedSet.ParseRow(lockedLines[i], "locked.tsv.gz", lineNo, sha);
                }
                catch (InvalidDataException ex)
                {
                    RecordFailure(ref fails, ex.Message);
                    continue;
                }

                if ((row.FirstByte & 1) != 1)
                    RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                        "locked.tsv.gz:{0} ({1}): expected odd first byte, got 0x{2:x2}", lineNo, row.H, row.FirstByte));

                if (tuningH.Contains(row.H))
                    RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                        "locked.tsv.gz:{0} ({1}): h also present in tuning.tsv", lineNo, row.H));

                if (!lockedH.Add(row.H))
                    RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                        "locked.tsv.gz:{0} ({1}): duplicate h", lineNo, row.H));

                if (row.KindIndex == 0 || row.KindIndex == 2)
                {
                    string expected = MixedSet.Hex12(MixedSet.Sha256Utf8(sha, MixedSet.Key(row.Text)));
                    if (!string.Equals(expected, row.H.Substring(0, 12), StringComparison.Ordinal))
                        RecordFailure(ref fails, string.Format(CultureInfo.InvariantCulture,
                            "locked.tsv.gz:{0} ({1}): text hash {2} does not match h", lineNo, row.H, expected));
                }
            }
        }

        if (tuningLines.Length > 0)
        {
            try
            {
                MixedSet.LoadTuning(tuningLines, "tuning.tsv");
            }
            catch (InvalidDataException ex)
            {
                RecordFailure(ref fails, "LoadTuning rejected tuning.tsv: " + ex.Message);
            }
        }

        if (lockedLines.Count > 0)
        {
            bool refused = false;
            try
            {
                MixedSet.LoadTuning(lockedLines, "locked.tsv.gz");
            }
            catch (InvalidDataException)
            {
                refused = true;
            }
            if (!refused)
                RecordFailure(ref fails, "LoadTuning did not throw on locked.tsv.gz rows");
        }

        if (fails > 0)
        {
            if (fails > 30)
                Console.WriteLine("FAIL ({0} more failures suppressed)", fails - 30);
            return 1;
        }

        Console.WriteLine("locked check: all passed");
        return 0;
    }

    static bool ScoresHasVersion(string scoresPath, string version)
    {
        if (!File.Exists(scoresPath)) return false;
        string[] lines = File.ReadAllLines(scoresPath, Encoding.UTF8);
        for (int i = 1; i < lines.Length; i++)
        {
            string line = lines[i];
            if (string.IsNullOrWhiteSpace(line)) continue;
            string[] cols = line.Split('\t');
            if (cols.Length >= 2 && string.Equals(cols[1], version, StringComparison.Ordinal))
                return true;
        }
        return false;
    }

    static string SanitizeField(string s)
    {
        if (string.IsNullOrEmpty(s)) return "";
        return s.Replace('\t', ' ').Replace('\r', ' ').Replace('\n', ' ').Trim();
    }

    static void AppendScoreRow(string scoresPath, string version, string commit, string dataHash12, MixedSet.Counts c, string note)
    {
        string dir = Path.GetDirectoryName(scoresPath);
        if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);

        bool needHeader = !File.Exists(scoresPath) || new FileInfo(scoresPath).Length == 0;
        bool needLeadingLf = false;
        if (!needHeader)
        {
            byte[] existing = File.ReadAllBytes(scoresPath);
            if (existing.Length > 0 && existing[existing.Length - 1] != (byte)'\n')
                needLeadingLf = true;
        }

        string date = DateTime.Now.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
        string row = string.Join("\t", new string[] {
            MixedSet.SetName,
            SanitizeField(version),
            date,
            SanitizeField(commit),
            dataHash12,
            c.TotalWords.ToString(CultureInfo.InvariantCulture),
            c.TotalWrong.ToString(CultureInfo.InvariantCulture),
            MixedSet.Pct(c.TotalWrong, c.TotalWords),
            string.Format(CultureInfo.InvariantCulture, "{0}/{1}", c.KindWrong[0], c.KindWords[0]),
            string.Format(CultureInfo.InvariantCulture, "{0}/{1}", c.KindWrong[1], c.KindWords[1]),
            string.Format(CultureInfo.InvariantCulture, "{0}/{1}", c.KindWrong[2], c.KindWords[2]),
            string.Format(CultureInfo.InvariantCulture, "{0}/{1}", c.KindWrong[3], c.KindWords[3]),
            string.Format(CultureInfo.InvariantCulture, "{0}/{1}", c.TotalInsertedWrong, c.TotalInsertedTotal),
            string.Format(CultureInfo.InvariantCulture, "{0}/{1}", c.InsertedUnseenWrong, c.InsertedUnseenTotal),
            c.NotAligned.ToString(CultureInfo.InvariantCulture),
            SanitizeField(note),
        });

        using (var fs = new FileStream(scoresPath, FileMode.Append, FileAccess.Write))
        using (var sw = new StreamWriter(fs, new UTF8Encoding(false)))
        {
            sw.NewLine = "\n";
            if (needHeader) sw.WriteLine(ScoresHeader);
            else if (needLeadingLf) sw.Write('\n');
            sw.WriteLine(row);
        }
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length == 0)
        {
            PrintUsage();
            return 2;
        }

        bool checkMode = false;
        string version = null;
        string sourceDir = null;
        string againReason = null;
        string scoresPath = DefaultScoresPath;
        string tuningPath = DefaultTuningPath;
        string lockedPath = DefaultLockedPath;

        for (int i = 0; i < args.Length; i++)
        {
            string a = args[i];
            if (a == "--check")
            {
                checkMode = true;
            }
            else if (a == "--again")
            {
                if (i + 1 >= args.Length)
                {
                    Console.WriteLine("--again requires a non-empty reason.");
                    PrintUsage();
                    return 2;
                }
                againReason = SanitizeField(args[++i]);
                if (againReason.Length == 0)
                {
                    Console.WriteLine("--again requires a non-empty reason.");
                    PrintUsage();
                    return 2;
                }
            }
            else if (a == "--source-dir")
            {
                if (i + 1 >= args.Length)
                {
                    PrintUsage();
                    return 2;
                }
                sourceDir = args[++i];
            }
            else if (a == "--scores")
            {
                if (i + 1 >= args.Length)
                {
                    PrintUsage();
                    return 2;
                }
                scoresPath = args[++i];
            }
            else if (a.StartsWith("-"))
            {
                Console.WriteLine("Unknown option: " + a);
                PrintUsage();
                return 2;
            }
            else if (version == null)
            {
                version = SanitizeField(a);
            }
            else
            {
                Console.WriteLine("Unexpected argument: " + a);
                PrintUsage();
                return 2;
            }
        }

        if (checkMode)
        {
            if (version != null || againReason != null)
            {
                Console.WriteLine("--check cannot be combined with a version or --again.");
                PrintUsage();
                return 2;
            }
            return RunCheck(tuningPath, lockedPath);
        }

        if (string.IsNullOrEmpty(version))
        {
            PrintUsage();
            return 2;
        }

        if (sourceDir == null)
        {
            string statusOut, statusErr;
            if (!RunGit("status --porcelain src assets", out statusOut, out statusErr))
            {
                Console.WriteLine("Refused: could not run git status on src and assets.");
                return 3;
            }
            if (!string.IsNullOrWhiteSpace(statusOut))
            {
                Console.WriteLine("Refused: uncommitted changes in src or assets. Commit first, or pass a source folder.");
                return 3;
            }
        }

        if (ScoresHasVersion(scoresPath, version) && againReason == null)
        {
            Console.WriteLine("Refused: {0} already has a score for {1}. Pass --again \"reason\" to record a second run.", scoresPath, version);
            return 3;
        }

        if (!File.Exists(lockedPath))
        {
            Console.WriteLine("file not found: " + lockedPath);
            return 2;
        }

        List<MixedSet.Row> rows;
        try
        {
            List<string> lines = ReadGzipLines(lockedPath);
            rows = MixedSet.ParseRows(lines, lockedPath);
        }
        catch (InvalidDataException ex)
        {
            Console.WriteLine("Refused locked file: " + ex.Message);
            return 3;
        }

        if (rows.Count == 0)
        {
            Console.WriteLine("Refused locked file: file has no rows");
            return 3;
        }
        for (int i = 0; i < rows.Count; i++)
        {
            if ((rows[i].FirstByte & 1) != 1)
            {
                Console.WriteLine("Refused locked file: row {0} ({1}) does not have an odd first byte", i + 1, rows[i].H);
                return 3;
            }
        }

        LangModel model = LangModel.FromResource();
        if (model == null)
        {
            Console.WriteLine("no word tables in this exe");
            return 2;
        }

        string commit = "-";
        string sourceLabel;
        if (sourceDir == null)
        {
            string headOut, headErr;
            if (RunGit("rev-parse --short HEAD", out headOut, out headErr) && !string.IsNullOrWhiteSpace(headOut))
                commit = headOut.Trim();
            sourceLabel = string.Format(CultureInfo.InvariantCulture, "{0} ({1})", version, commit);
        }
        else
        {
            string refOut, refErr;
            if (IsSafeGitRefToken(version) &&
                RunGit("rev-parse --short --verify \"" + version + "^{commit}\"", out refOut, out refErr) &&
                !string.IsNullOrWhiteSpace(refOut))
            {
                commit = refOut.Trim();
                sourceLabel = string.Format(CultureInfo.InvariantCulture, "{0} ({1})", version, commit);
            }
            else
            {
                sourceLabel = string.Format(CultureInfo.InvariantCulture, "{0} ({1})", version, sourceDir);
            }
        }

        string dataHash12 = MixedSet.FileSha256Hex12(lockedPath);
        MixedSet.Counts on = MixedSet.Score(rows, () => new Composer { Model = model, ShortcutsEnabled = false, AutoDetect = true });
        MixedSet.Counts plain = MixedSet.Score(rows, () => new Composer { Model = model, ShortcutsEnabled = false, AutoDetect = false });

        MixedSet.PrintTable(Console.Out, "locked", dataHash12, sourceLabel, on, plain);
        AppendScoreRow(scoresPath, version, commit, dataHash12, on, againReason ?? "");
        return 0;
    }
}
