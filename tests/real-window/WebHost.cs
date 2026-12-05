// A WinForms window with one WebView2 control that shows the test page. The window title
// follows the title of the page. Usage: webhost.exe <page url> <folder for the browser data>
// With a third argument, a script file, the page may come from the internet and the script
// runs in it. That is for the "editors" part, which types into public demo pages.
using System;
using System.IO;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

static class WebHost
{
    [STAThread]
    static void Main(string[] args)
    {
        string script = args.Length > 2 ? File.ReadAllText(args[2]) : null;
        var form = new Form { Text = "vietype-test|loading", Width = script == null ? 640 : 1100, Height = script == null ? 520 : 760, TopMost = true };
        var web = new WebView2 { Dock = DockStyle.Fill };
        form.Controls.Add(web);
        form.Shown += async (s, e) =>
        {
            try
            {
                // Without a script the browser can reach no other computer.
                var options = new CoreWebView2EnvironmentOptions(script == null ? "--host-resolver-rules=\"MAP * 127.0.0.1\"" : "");
                CoreWebView2Environment env = await CoreWebView2Environment.CreateAsync(null, args[1], options);
                await web.EnsureCoreWebView2Async(env);
                if (script != null) await web.CoreWebView2.AddScriptToExecuteOnDocumentCreatedAsync(script);
                // The name of the host stays in the title, because a page from the internet sets titles of its own.
                web.CoreWebView2.DocumentTitleChanged += (s2, e2) => { form.Text = (script == null ? "" : "vietype-live-host ") + web.CoreWebView2.DocumentTitle; };
                web.CoreWebView2.NavigationCompleted += (s3, e3) => { form.Activate(); web.Focus(); };
                web.CoreWebView2.Navigate(args[0]);
            }
            catch (Exception ex) { form.Text = "webhost error: " + ex.Message; }
        };
        Application.Run(form);
    }
}
