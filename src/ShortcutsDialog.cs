// Small WinForms editor for text shortcuts ("Sửa gõ tắt...").

using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.CompilerServices;
using System.Windows.Forms;

namespace Vietype
{
    // Isolated host so TrayApp never loads System.Windows.Forms or System.Drawing until
    // the user opens "Sửa gõ tắt...".
    static class ShortcutsEditorHost
    {
        static bool visualStylesDone;
        static ShortcutsDialog activeDialog;

        [MethodImpl(MethodImplOptions.NoInlining)]
        public static Dictionary<string, string> Show(IDictionary<string, string> current, Action<bool> pauseTyping)
        {
            if (activeDialog != null && !activeDialog.IsDisposed)
            {
                activeDialog.Activate();
                return null;
            }
            if (!visualStylesDone)
            {
                visualStylesDone = true;
                try
                {
                    Application.EnableVisualStyles();
                    Application.SetCompatibleTextRenderingDefault(false);
                }
                catch (InvalidOperationException) { }
                // An error in the editor's own code. Without this, Windows Forms shows a
                // window of its own with the error's text. The editor stays open.
                Application.ThreadException += delegate (object s, System.Threading.ThreadExceptionEventArgs e)
                {
                    Crash.Small(e.Exception, CrashReport.InDialog);
                };
            }
            Dictionary<string, string> result = null;
            using (activeDialog = new ShortcutsDialog(current, pauseTyping))
            {
                if (activeDialog.ShowDialog() == DialogResult.OK && activeDialog.Result != null)
                    result = activeDialog.Result;
            }
            activeDialog = null;
            return result;
        }
    }

    sealed class ShortcutsDialog : Form
    {
        readonly DataGridView grid;
        public Dictionary<string, string> Result { get; private set; }

        // pauseTyping(true) is called while the key column of this window has the focus.
        public ShortcutsDialog(IDictionary<string, string> current, Action<bool> pauseTyping)
        {
            SuspendLayout();
            Text = "Sửa gõ tắt";
            StartPosition = FormStartPosition.CenterScreen;
            MaximizeBox = false;
            MinimizeBox = false;
            Font = new Font("Segoe UI", 9f);
            // Every size below is in pixels at 100% screen scale. The text grows with the scale
            // of the screen, so the window and its controls must grow with it: until v0.4.1 the
            // hint lost its last line at 125% and "Xóa dòng" did not fit its button at 150%.
            // 7 x 15 is the size of this font at 100%.
            AutoScaleDimensions = new SizeF(7F, 15F);
            AutoScaleMode = AutoScaleMode.Font;
            ClientSize = new Size(420, 340);
            MinimumSize = new Size(340, 260);

            var hint = new Label
            {
                Text = "Nhập chữ viết tắt ở cột Gõ và nội dung thay thế ở cột Thành (không phân biệt hoa thường). " +
                       "Ở cột Gõ, vietype tạm ngừng bỏ dấu để chữ viết tắt giữ đúng phím bạn bấm.",
                Dock = DockStyle.Top,
                AutoSize = false,
                Height = 66, // three lines of text
                Padding = new Padding(10, 10, 10, 4)
            };

            grid = new DataGridView
            {
                Dock = DockStyle.Fill,
                AllowUserToAddRows = true,
                AllowUserToDeleteRows = true,
                AllowUserToResizeRows = false,
                AutoSizeColumnsMode = DataGridViewAutoSizeColumnsMode.Fill,
                BackgroundColor = SystemColors.Window,
                BorderStyle = BorderStyle.Fixed3D,
                ColumnHeadersHeightSizeMode = DataGridViewColumnHeadersHeightSizeMode.AutoSize
            };
            grid.RowTemplate.Height = Font.Height + 7; // rows do not grow with the scale by themselves
            var keyCol = new DataGridViewTextBoxColumn { Name = "Key", HeaderText = "Gõ", FillWeight = 35 };
            var valCol = new DataGridViewTextBoxColumn { Name = "Value", HeaderText = "Thành", FillWeight = 65 };
            grid.Columns.Add(keyCol);
            grid.Columns.Add(valCol);

            if (current != null)
            {
                var keys = new List<string>(current.Keys);
                keys.Sort(StringComparer.OrdinalIgnoreCase);
                foreach (string k in keys)
                    grid.Rows.Add(k, current[k]);
            }

            var gridHost = new Panel { Dock = DockStyle.Fill, Padding = new Padding(10, 4, 10, 8) };
            gridHost.Controls.Add(grid);

            var deleteBtn = new Button { Text = "Xóa dòng", Width = 86, Height = 28, Location = new Point(10, 8), Anchor = AnchorStyles.Left | AnchorStyles.Bottom };
            deleteBtn.Click += delegate { DeleteSelectedRows(); };

            var saveBtn = new Button { Text = "Lưu", Width = 80, Height = 28, Location = new Point(242, 8), Anchor = AnchorStyles.Right | AnchorStyles.Bottom };
            saveBtn.Click += delegate { OnSave(); };

            var cancelBtn = new Button { Text = "Hủy", Width = 80, Height = 28, Location = new Point(330, 8), Anchor = AnchorStyles.Right | AnchorStyles.Bottom, DialogResult = DialogResult.Cancel };

            // The width is set before the buttons go in. The two buttons on the right keep their
            // distance from the right edge, and with the default width of 200 they ended up
            // outside the window.
            var footer = new Panel { Dock = DockStyle.Bottom, Height = 44, Width = 420 };
            footer.Controls.Add(deleteBtn);
            footer.Controls.Add(saveBtn);
            footer.Controls.Add(cancelBtn);

            CancelButton = cancelBtn;

            if (pauseTyping != null)
            {
                EventHandler update = delegate
                {
                    pauseTyping(Form.ActiveForm == this && grid.CurrentCell != null &&
                                grid.CurrentCell.ColumnIndex == 0);
                };
                grid.CurrentCellChanged += update;
                Activated += update;
                Deactivate += delegate { pauseTyping(false); };
                FormClosed += delegate { pauseTyping(false); };
            }

            Controls.Add(gridHost);
            Controls.Add(hint);
            Controls.Add(footer);
            ResumeLayout(false);
            PerformLayout();
        }

        void DeleteSelectedRows()
        {
            grid.EndEdit();
            var toRemove = new List<DataGridViewRow>();
            foreach (DataGridViewRow row in grid.SelectedRows)
            {
                if (!row.IsNewRow) toRemove.Add(row);
            }
            if (toRemove.Count == 0 && grid.CurrentRow != null && !grid.CurrentRow.IsNewRow)
                toRemove.Add(grid.CurrentRow);
            foreach (DataGridViewRow row in toRemove)
                grid.Rows.Remove(row);
        }

        void OnSave()
        {
            grid.EndEdit();
            var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (DataGridViewRow row in grid.Rows)
            {
                if (row.IsNewRow) continue;
                string k = row.Cells[0].Value == null ? "" : row.Cells[0].Value.ToString().Trim();
                string v = row.Cells[1].Value == null ? "" : Features.CleanExpansion(row.Cells[1].Value.ToString());
                if (k.Length == 0 && v.Trim().Length == 0) continue;
                if (k.Length == 0 || v.Length == 0)
                {
                    MessageBox.Show(this, "Mỗi dòng cần có cả cột Gõ và cột Thành.", "Sửa gõ tắt",
                        MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                for (int i = 0; i < k.Length; i++)
                {
                    if (char.IsWhiteSpace(k[i]) || char.IsControl(k[i]))
                    {
                        MessageBox.Show(this, "Từ viết tắt ở cột Gõ không được chứa dấu cách: " + k, "Sửa gõ tắt",
                            MessageBoxButtons.OK, MessageBoxIcon.Warning);
                        return;
                    }
                }
                if (k.Length > Features.MaxShortcutKey)
                {
                    MessageBox.Show(this, "Từ viết tắt ở cột Gõ dài quá " + Features.MaxShortcutKey + " ký tự: " + k, "Sửa gõ tắt",
                        MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                if (map.ContainsKey(k))
                {
                    MessageBox.Show(this, "Trùng từ viết tắt: " + k, "Sửa gõ tắt",
                        MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                map[k] = v;
            }
            // The list is read back only up to this many lines, so a longer one would lose
            // its last lines at the next start with no message.
            if (map.Count > Features.MaxShortcuts)
            {
                MessageBox.Show(this, "Danh sách có " + map.Count + " dòng. Gõ tắt lưu được nhiều nhất " +
                    Features.MaxShortcuts + " dòng.", "Sửa gõ tắt", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }
            Result = map;
            DialogResult = DialogResult.OK;
            Close();
        }
    }
}
