# Shows a Qt 6 window with one normal QLineEdit and one QLineEdit in Password echo mode,
# for the "qtpassword" part of tests\RealWindowTest.cs. Prints both values as JSON on stdout
# when stdin receives a line "done" or when the window closes.
# Usage: .venv\Scripts\python.exe tests\real-window\qt-password.py [window title]

import json
import sys
import threading

from PySide6.QtCore import QObject, Qt, Signal
from PySide6.QtWidgets import QApplication, QLabel, QLineEdit, QVBoxLayout, QWidget


class StdinBridge(QObject):
    done = Signal()


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    title = sys.argv[1] if len(sys.argv) > 1 else "vietype-qt-password"
    app = QApplication(sys.argv[:1])

    window = QWidget()
    window.setWindowTitle(title)
    window.setWindowFlag(Qt.WindowType.WindowStaysOnTopHint, True)
    window.resize(400, 140)

    layout = QVBoxLayout(window)
    normal = QLineEdit()
    normal.setAccessibleName("Normal")
    password = QLineEdit()
    password.setAccessibleName("Password")
    password.setEchoMode(QLineEdit.EchoMode.Password)

    layout.addWidget(QLabel("Normal:"))
    layout.addWidget(normal)
    layout.addWidget(QLabel("Password:"))
    layout.addWidget(password)
    QWidget.setTabOrder(normal, password)

    printed = [False]

    def dump():
        if printed[0]:
            return
        printed[0] = True
        print(
            json.dumps(
                {"normal": normal.text(), "password": password.text()},
                ensure_ascii=False,
            ),
            flush=True,
        )

    app.aboutToQuit.connect(dump)

    bridge = StdinBridge()
    bridge.done.connect(window.close)

    def watch_stdin():
        try:
            for line in sys.stdin:
                # The test's pipe can start with a UTF-8 byte-order mark when the console
                # code page is 65001, and str.strip() keeps it.
                if line.strip().lstrip("﻿") == "done":
                    bridge.done.emit()
                    break
        except Exception:
            pass

    threading.Thread(target=watch_stdin, daemon=True).start()

    window.show()
    window.raise_()
    window.activateWindow()
    normal.setFocus()
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
