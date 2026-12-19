#!/usr/bin/env python3
# アクセシビリティ (AT-SPI) から、アプリごとの窓とその中の要素を読んで操作する。GNOME の Wayland には、ほかのアプリの窓と
# フォーカスを読む口 (hyprctl のようなもの) が無いので、窓もこれで読む (linux-gnome.mjs)。WebLAV のウィンドウの中のページは、
# どのデスクトップでもこれで読む (linux-web.mjs)。
#   atspi.py windows                 窓の一覧 (アプリ・題・見えているか・前面か) を JSON で出す
#   atspi.py press <ボタンの名前>     見えている窓のうち、その名前のボタンを1つ押す。押せたら 0、無ければ 1 で終わる
#   atspi.py elements <アプリ>        そのアプリの窓の中の、名前のある見えている要素 (役割・名前) を JSON で出す
#   atspi.py act <アプリ> <役割> <名前> <press|focus>   要素を1つ押すか、フォーカスを移す。できたら 0、無ければ 1 で終わる
import json
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

# GTK のファイル選択の窓は DIALOG でなく FILE_CHOOSER の役割で出る
WINDOW_ROLES = {Atspi.Role.FRAME, Atspi.Role.WINDOW, Atspi.Role.DIALOG, Atspi.Role.FILE_CHOOSER}


def top_windows():
    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if app is None:
            continue
        try:
            count = app.get_child_count()
        except Exception:
            continue
        for j in range(count):
            try:
                win = app.get_child_at_index(j)
                if win is not None and win.get_role() in WINDOW_ROLES:
                    yield app, win
            except Exception:
                # 読んでいる間に閉じた窓は飛ばす
                continue


def find_button(node, name, depth=0):
    if depth > 30:
        return None
    try:
        if node.get_role() == Atspi.Role.BUTTON and node.get_name() == name:
            return node
        count = node.get_child_count()
    except Exception:
        return None
    for k in range(count):
        # 読めない子 (読んでいる間に消えたものなど) があっても、ほかの子は探す
        try:
            found = find_button(node.get_child_at_index(k), name, depth + 1)
        except Exception:
            continue
        if found is not None:
            return found
    return None


def showing_elements(app_name):
    """見えている要素を、後から開いた窓のものが先になる順にたどる"""
    stack = [win for app, win in top_windows() if app.get_name() == app_name]
    while stack:
        node = stack.pop()
        # 読んでいる間に消えた要素は飛ばす
        try:
            # 見えていない要素の中も見る (WebKitGTK は、ページの入れ物を見えているものとして出さない)
            if node.get_state_set().contains(Atspi.StateType.SHOWING):
                yield node
            children = [node.get_child_at_index(k) for k in range(node.get_child_count())]
        except Exception:
            continue
        stack.extend(child for child in reversed(children) if child is not None)


if sys.argv[1] == "windows":
    windows = []
    for app, win in top_windows():
        try:
            states = win.get_state_set()
            windows.append(
                {
                    "app": app.get_name(),
                    "title": win.get_name(),
                    "showing": states.contains(Atspi.StateType.SHOWING),
                    "active": states.contains(Atspi.StateType.ACTIVE),
                }
            )
        except Exception:
            # 読んでいる間に閉じた窓は飛ばす
            continue
    print(json.dumps(windows, ensure_ascii=False))
elif sys.argv[1] == "press":
    for _, win in top_windows():
        if not win.get_state_set().contains(Atspi.StateType.SHOWING):
            continue
        button = find_button(win, sys.argv[2])
        if button is not None:
            button.get_action_iface().do_action(0)
            sys.exit(0)
    sys.exit(1)
elif sys.argv[1] == "elements":
    found = []
    for node in showing_elements(sys.argv[2]):
        try:
            if node.get_name():
                found.append({"role": node.get_role_name(), "name": node.get_name()})
        except Exception:
            continue
    print(json.dumps(found, ensure_ascii=False))
elif sys.argv[1] == "act":
    _, _, app_name, role, name, action = sys.argv
    for node in showing_elements(app_name):
        try:
            if node.get_role_name() != role or node.get_name() != name:
                continue
            if action == "focus":
                done = node.get_component_iface().grab_focus()
            else:
                done = node.get_action_iface().do_action(0)
        except Exception:
            continue
        sys.exit(0 if done else 1)
    sys.exit(1)
elif sys.argv[1] == "tree":
    Atspi.init()
    def walk(node, depth):
        try:
            print("  " * depth, node.get_role_name(), repr(node.get_name()), node.get_child_count(), "S" if node.get_state_set().contains(Atspi.StateType.SHOWING) else "-")
            if depth < 25:
                for k in range(node.get_child_count()):
                    walk(node.get_child_at_index(k), depth + 1)
        except Exception as e:
            print("  " * depth, "!", e)
    for app, win in top_windows():
        if app.get_name() == sys.argv[2]:
            walk(win, 0)
