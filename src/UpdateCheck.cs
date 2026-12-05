// The update check (roadmap U1, decisions D3, D15 and D20). This is the only file of the
// app with network code, and the network code is one method, Fetch. Fetch runs only in a
// process of its own, "vietype.exe --check-update", which Program.Main sends here before it
// makes the app: that process has no keyboard hook, reads no setting and never holds typed
// text. It sends one request, the same for every copy of the app, reads at most 64 KB of the
// answer as bytes, takes three numbers from it and ends. The three numbers are its exit code.
// The app decides when to ask (Next), reads the exit code (IsVersion) and opens ReleasesUrl,
// a fixed address, when the user clicks. Nothing from the answer is ever shown as text or
// used as an address. tests\source-rules.ps1 holds this file to that.

using System;
using System.Threading;

namespace Vietype
{
    public static class UpdateCheck
    {
        public const string ApiUrl = "https://api.github.com/repos/tuanopoly/vietype/releases/latest";
        public const string ReleasesUrl = "https://github.com/tuanopoly/vietype/releases";
        public const string Agent = "vietype";
        public const string ChildSwitch = "--check-update";

        public const int NoAnswer = 0;         // the exit code when there is no version to report
        public const int MaxBody = 65536;      // bytes of the answer that are read
        public const int RequestMs = 10000;    // each step of the request
        public const int ChildMs = 20000;      // the checking process ends itself after this
        public const int WaitMs = 25000;       // the app stops waiting for it, and ends it, after this
        public const int SettleTicks = 120;    // on-time one-second ticks before the app asks
        public const long DayTicks = 864000000000L, HourTicks = 36000000000L;
        public const int Wait = 0, Notice = 1, Ask = 2, Reset = 3;

        // True when a check is due. now and last are UTC times in .NET ticks; last is 0 when
        // there was none. A time more than an hour in the future is a broken clock or a
        // changed value, and counts as none.
        public static bool Due(long now, long last)
        {
            if (last <= 0) return true;
            if (last > now) return last - now > HourTicks;
            return now - last >= DayTicks;
        }

        // What the app does at a tick. settled counts the one-second ticks that came on time
        // since the start or since the last late one (a resume from sleep). When last is more
        // than an hour in the future (a backward clock step or a bad value) after the notice,
        // Reset tells the app to record now and wait a day instead of asking right away.
        public static int Next(bool on, bool noticeShown, bool busy, int settled, long now, long last)
        {
            if (!on || busy || settled < SettleTicks || !Due(now, last)) return Wait;
            if (!noticeShown) return Notice;
            if (last > now) return Reset;
            return Ask;
        }

        // A version as one number: 0x56 in the top byte, then major, minor and patch, each 0
        // to 255. Two such numbers compare as the versions do. No error code of Windows has
        // this form, so a process that crashed or was ended reports no version.
        public static int Encode(int major, int minor, int patch)
        {
            if (major < 0 || major > 255 || minor < 0 || minor > 255 || patch < 0 || patch > 255) return NoAnswer;
            return 0x56000000 | major << 16 | minor << 8 | patch;
        }

        public static bool IsVersion(int code)
        {
            return (code >> 24) == 0x56;
        }

        public static bool Newer(int latest, int current)
        {
            return IsVersion(latest) && IsVersion(current) && latest > current;
        }

        // True when the app tells the user: the answer is newer than this copy, and it is
        // not the version the app told the user about last.
        public static bool Tell(int latest, int current, int told)
        {
            return Newer(latest, current) && latest != told;
        }

        // "0.6.1", or null for a number that is no version.
        public static string Text(int code)
        {
            if (!IsVersion(code)) return null;
            return ((code >> 16) & 0xFF) + "." + ((code >> 8) & 0xFF) + "." + (code & 0xFF);
        }

        // The line in "Giới thiệu" about the last check. when is the local time of the last
        // request, as text.
        public static string Status(bool on, bool asked, int latest, int current, string when)
        {
            if (!on) return "Tự kiểm tra bản mới: đang tắt.";
            if (!asked) return "Tự kiểm tra bản mới: đang bật, chưa hỏi GitHub lần nào.";
            if (!IsVersion(latest))
                return "Lần hỏi gần nhất (" + when + ") không có câu trả lời. vietype sẽ hỏi lại sau một ngày.";
            return "Lần hỏi gần nhất (" + when + "): bản mới nhất trên GitHub là " + Text(latest) +
                ", bạn đang dùng bản " + Text(current) + "." +
                (Newer(latest, current) ? " Bấm \"Mở trang tải về\" để lấy bản mới." : "");
        }

        // The app's own version, "0.6.0".
        public static int ParseVersion(string text)
        {
            if (text == null || text.Length > 11) return NoAnswer;
            var bytes = new byte[text.Length];
            for (int i = 0; i < text.Length; i++)
            {
                if (text[i] > 127) return NoAnswer;
                bytes[i] = (byte)text[i];
            }
            int pos = 0;
            int code = ReadVersion(bytes, bytes.Length, ref pos);
            return pos == bytes.Length ? code : NoAnswer;
        }

        // Finds the first "tag_name" key in the answer and reads its value, which must be
        // three numbers with dots between them, with or without a "v" in front: "v0.6.1".
        // Anything else is no answer. The bytes are never made into text.
        public static int ParseTag(byte[] body, int length)
        {
            if (body == null) return NoAnswer;
            if (length > body.Length) length = body.Length;
            const string key = "\"tag_name\"";
            int at = -1;
            for (int i = 0; i + key.Length <= length && at < 0; i++)
            {
                if (i > 0 && body[i - 1] != '{' && body[i - 1] != ',' &&
                    body[i - 1] != ' ' && body[i - 1] != '\t' && body[i - 1] != '\r' && body[i - 1] != '\n')
                    continue;
                int j = 0;
                while (j < key.Length && body[i + j] == key[j]) j++;
                if (j == key.Length) at = i + key.Length;
            }
            if (at < 0) return NoAnswer;
            int pos = SkipSpace(body, length, at);
            if (pos >= length || body[pos] != ':') return NoAnswer;
            pos = SkipSpace(body, length, pos + 1);
            if (pos >= length || body[pos] != '"') return NoAnswer;
            pos++;
            if (pos < length && body[pos] == 'v') pos++;
            int code = ReadVersion(body, length, ref pos);
            if (pos >= length || body[pos] != '"') return NoAnswer;
            return code;
        }

        static int SkipSpace(byte[] b, int length, int pos)
        {
            int end = pos + 16;
            while (pos < length && pos < end && (b[pos] == ' ' || b[pos] == '\t' || b[pos] == '\r' || b[pos] == '\n')) pos++;
            return pos;
        }

        static int ReadVersion(byte[] b, int length, ref int pos)
        {
            int major = ReadNumber(b, length, ref pos);
            if (major < 0 || pos >= length || b[pos] != '.') return NoAnswer;
            pos++;
            int minor = ReadNumber(b, length, ref pos);
            if (minor < 0 || pos >= length || b[pos] != '.') return NoAnswer;
            pos++;
            int patch = ReadNumber(b, length, ref pos);
            if (patch < 0) return NoAnswer;
            return Encode(major, minor, patch);
        }

        // One to three digits, no zero in front of another digit, at most 255. -1 otherwise.
        static int ReadNumber(byte[] b, int length, ref int pos)
        {
            int start = pos, n = 0;
            while (pos < length && pos - start < 4 && b[pos] >= '0' && b[pos] <= '9')
            {
                n = n * 10 + (b[pos] - '0');
                pos++;
            }
            int digits = pos - start;
            if (digits == 0 || digits > 3 || n > 255 || (digits > 1 && b[start] == '0')) return -1;
            return n;
        }

        // The whole life of "vietype.exe --check-update". Returns the exit code.
        public static int Child()
        {
            try
            {
                AppDomain.CurrentDomain.UnhandledException += delegate { Environment.Exit(NoAnswer); };
                var guard = new Thread((ThreadStart)delegate { Thread.Sleep(ChildMs); Environment.Exit(NoAnswer); });
                guard.IsBackground = true;
                guard.Start();
                return Fetch();
            }
            catch (Exception) { return NoAnswer; }
        }

        // The one request. It takes nothing in, so it can send nothing of the PC or the user.
        // TLS 1.2 is named because this build carries no target framework attribute, so .NET
        // gives it the defaults of version 4.0, SSL 3 and TLS 1.0, which GitHub refuses.
        static int Fetch()
        {
            System.Net.ServicePointManager.SecurityProtocol = System.Net.SecurityProtocolType.Tls12;
            var request = (System.Net.HttpWebRequest)System.Net.WebRequest.Create(ApiUrl);
            request.Method = "GET";
            request.UserAgent = Agent;
            request.Accept = "application/vnd.github+json";
            request.AllowAutoRedirect = false;
            request.KeepAlive = false;
            request.Timeout = RequestMs;
            request.ReadWriteTimeout = RequestMs;
            using (var response = (System.Net.HttpWebResponse)request.GetResponse())
            {
                if ((int)response.StatusCode != 200) return NoAnswer;
                var body = new byte[MaxBody];
                int length = 0, read;
                using (System.IO.Stream stream = response.GetResponseStream())
                {
                    while (length < body.Length && (read = stream.Read(body, length, body.Length - length)) > 0)
                        length += read;
                    request.Abort(); // a longer answer is not read to its end
                }
                return ParseTag(body, length);
            }
        }
    }
}
