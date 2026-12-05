// Types a KeePass key sequence into the window in front with KeePass's own auto-type code.
// It must sit beside KeePass.exe. Usage: kptype.exe "user{TAB}password"
using System;
using System.Threading;

static class KpType
{
    [STAThread]
    static int Main(string[] args)
    {
        try
        {
            Thread.Sleep(200);
            KeePass.Util.SendInputEx.SendKeysWait(args[0], false);
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.ToString());
            return 1;
        }
    }
}
