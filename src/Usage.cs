// Usage counters (roadmap M3, decision D16): four numbers a day, kept on this PC for 30
// days. Words finished while vietype is on, Shift-twice flips, Ctrl+Shift switches, and the
// times the app put the typed keys back by itself. No keys, no words, no program names.
// This class holds the days and writes the text that "Chép số liệu" copies. It has no
// clock, no registry and no file: the app passes the date and stores the rows, so tests can
// pass any date. A row from the registry is taken only when every part of it is a date, a
// version or a number, so the copied text can hold nothing else.

using System;
using System.Collections.Generic;
using System.Text;

namespace Vietype
{
    public sealed class Usage
    {
        public const int KeepDays = 30;        // today and the 29 days before it
        public const int MaxCount = 99999999;  // a count stops here
        public const int MaxValues = 64;       // a registry key with more values than this is not this app's
        public const int FlushTicks = 300;     // seconds between two writes to the registry

        struct Day
        {
            public DateTime Date;
            public string Version;
            public int Words, Flips, Toggles, Restores;
        }

        readonly List<Day> days = new List<Day>(); // oldest first

        public int Days { get { return days.Count; } }

        // The name of a day's registry value: "2026-12-05".
        public static string Name(DateTime day)
        {
            return Pad(day.Year, 4) + "-" + Pad(day.Month, 2) + "-" + Pad(day.Day, 2);
        }

        static string Pad(int n, int width)
        {
            string s = n.ToString(System.Globalization.CultureInfo.InvariantCulture);
            return s.Length >= width ? s : new string('0', width - s.Length) + s;
        }

        static bool Digits(string s, int from, int count, out int value)
        {
            value = 0;
            if (count < 1 || count > 8 || from + count > s.Length) return false;
            for (int i = from; i < from + count; i++)
            {
                if (s[i] < '0' || s[i] > '9') return false;
                value = value * 10 + (s[i] - '0');
            }
            return true;
        }

        public static bool TryName(string name, out DateTime day)
        {
            day = DateTime.MinValue;
            int y, m, d;
            if (name == null || name.Length != 10 || name[4] != '-' || name[7] != '-') return false;
            if (!Digits(name, 0, 4, out y) || !Digits(name, 5, 2, out m) || !Digits(name, 8, 2, out d)) return false;
            if (y < 2000 || m < 1 || m > 12 || d < 1 || d > DateTime.DaysInMonth(y, m)) return false;
            day = new DateTime(y, m, d);
            return true;
        }

        // Three numbers of one to three digits with dots between them.
        public static bool IsVersion(string s)
        {
            if (s == null || s.Length < 5 || s.Length > 11) return false;
            string[] parts = s.Split('.');
            if (parts.Length != 3) return false;
            int n;
            foreach (string p in parts)
                if (p.Length > 3 || !Digits(p, 0, p.Length, out n)) return false;
            return true;
        }

        // One stored row: the value's name and its text, "0.6.0 1532 12 3 87". False when it
        // is not a row this app wrote; the app then deletes that value.
        public bool Load(string name, string data)
        {
            DateTime date;
            if (!TryName(name, out date) || data == null || data.Length > 60) return false;
            string[] parts = data.Split(' ');
            if (parts.Length != 5 || !IsVersion(parts[0])) return false;
            var day = new Day { Date = date, Version = parts[0] };
            if (!Digits(parts[1], 0, parts[1].Length, out day.Words) || !Digits(parts[2], 0, parts[2].Length, out day.Flips) ||
                !Digits(parts[3], 0, parts[3].Length, out day.Toggles) || !Digits(parts[4], 0, parts[4].Length, out day.Restores))
                return false;
            if (Find(date) >= 0) return false;
            Insert(day);
            return true;
        }

        int Find(DateTime date)
        {
            for (int i = 0; i < days.Count; i++) if (days[i].Date == date) return i;
            return -1;
        }

        void Insert(Day day)
        {
            int at = 0;
            while (at < days.Count && days[at].Date < day.Date) at++;
            days.Insert(at, day);
        }

        static int Sum(int have, int more)
        {
            if (more <= 0) return have;
            long n = (long)have + more;
            return n > MaxCount ? MaxCount : (int)n;
        }

        // Adds to the day's numbers. The day gets the version that added last.
        public void Add(DateTime today, string version, int words, int flips, int toggles, int restores)
        {
            today = today.Date;
            if (!IsVersion(version)) return;
            int at = Find(today);
            Day day = at >= 0 ? days[at] : new Day { Date = today };
            day.Version = version;
            day.Words = Sum(day.Words, words);
            day.Flips = Sum(day.Flips, flips);
            day.Toggles = Sum(day.Toggles, toggles);
            day.Restores = Sum(day.Restores, restores);
            if (at >= 0) days[at] = day; else Insert(day);
        }

        // The text of a day's registry value, or null when there is no such day.
        public string Row(DateTime day)
        {
            int at = Find(day.Date);
            if (at < 0) return null;
            Day d = days[at];
            return d.Version + " " + Num(d.Words) + " " + Num(d.Flips) + " " + Num(d.Toggles) + " " + Num(d.Restores);
        }

        static string Num(long n) { return n.ToString(System.Globalization.CultureInfo.InvariantCulture); }

        // Drops the days older than 30 days, and the days after tomorrow (a clock that was
        // wrong). Returns their names, so the app can delete those registry values.
        public List<string> Expire(DateTime today)
        {
            today = today.Date;
            DateTime first = today.AddDays(1 - KeepDays), last = today.AddDays(1);
            var gone = new List<string>();
            for (int i = days.Count - 1; i >= 0; i--)
            {
                if (days[i].Date >= first && days[i].Date <= last) continue;
                gone.Add(Name(days[i].Date));
                days.RemoveAt(i);
            }
            return gone;
        }

        // The text that "Chép số liệu" copies. It is built from fixed words, dates, versions
        // and numbers.
        public string Summary(string version)
        {
            var sb = new StringBuilder(1600);
            sb.Append("vietype ").Append(IsVersion(version) ? version : "?").Append(", số liệu sử dụng\r\n");
            sb.Append("Chỉ là số đếm: không có phím, không có chữ, không có tên chương trình.\r\n");
            if (days.Count == 0)
            {
                sb.Append("Chưa có số liệu.\r\n");
                return sb.ToString();
            }
            sb.Append("ngày, bản, số chữ, Shift hai lần, Ctrl+Shift, tự trả phím\r\n");
            long words = 0, flips = 0;
            foreach (Day d in days)
            {
                sb.Append(Name(d.Date)).Append(", ").Append(d.Version).Append(", ").Append(Num(d.Words)).Append(", ")
                  .Append(Num(d.Flips)).Append(", ").Append(Num(d.Toggles)).Append(", ").Append(Num(d.Restores)).Append("\r\n");
                words += d.Words; flips += d.Flips;
            }
            sb.Append(Total()).Append("\r\n");
            if (words > 0)
            {
                long r = flips * 10000 / words; // hundredths of flips per 100 words, cut, not rounded
                sb.Append("Shift hai lần trên 100 chữ: ").Append(Num(r / 100)).Append('.').Append(Pad((int)(r % 100), 2)).Append("\r\n");
            }
            return sb.ToString();
        }

        // One line with the sums, for "Giới thiệu" and for the copied text.
        public string Total()
        {
            if (days.Count == 0) return "Chưa có số liệu.";
            long words = 0, flips = 0, toggles = 0, restores = 0;
            foreach (Day d in days) { words += d.Words; flips += d.Flips; toggles += d.Toggles; restores += d.Restores; }
            return "Tổng " + Num(days.Count) + " ngày: " + Num(words) + " chữ, " + Num(flips) + " lần Shift hai lần, " +
                Num(toggles) + " lần Ctrl+Shift, " + Num(restores) + " lần tự trả phím.";
        }
    }
}
