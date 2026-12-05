# Writes copies of src\LangModel.cs and src\Composer.cs into build\tune-src\ in which the
# numbers that eval\Tune.cs searches are fields, not constants. The app's own source stays as
# it is. eval\run-tune.cmd runs this, then compiles the tuner against the copies.
import io
import os
import sys

root = sys.argv[1]
out = os.path.join(root, 'build', 'tune-src')
os.makedirs(out, exist_ok=True)

EDITS = {
    'LangModel.cs': [
        ('public const double Bias = 0.0, EnFloor = 1.0, ViFloor = 3.25, Invalid = -20;',
         'public const double Bias = 0.0, Invalid = -20; public static double EnFloor = 1.0, ViFloor = 3.25;'),
        ('public const double ChatFloor =', 'public static double ChatFloor ='),
        ('public const double ChatPenalty =', 'public static double ChatPenalty ='),
    ],
    'Composer.cs': [
        ('readonly LangContext ctx = new LangContext();', 'public LangContext ctx = new LangContext();'),
        ('const double AbbreviationVi =', 'public static double AbbreviationVi ='),
        ('const double AbbreviationEn =', 'public static double AbbreviationEn ='),
        ('const bool NeutralShortForms =', 'public static bool NeutralShortForms ='),
        ('const double SplitPenalty =', 'public static double SplitPenalty ='),
    ],
}

for name, edits in EDITS.items():
    text = io.open(os.path.join(root, 'src', name), encoding='utf-8', newline='').read()
    for old, new in edits:
        if text.count(old) != 1:
            raise SystemExit('%s: %d matches for %r' % (name, text.count(old), old))
        text = text.replace(old, new)
    io.open(os.path.join(out, name), 'w', encoding='utf-8', newline='').write(text)
print('tunable copies written to', out)
