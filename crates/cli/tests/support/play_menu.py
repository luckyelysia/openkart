"""Exercise the no-argument player in an isolated terminal, without opening a race."""
import fcntl
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import sys
import termios
import time

master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 25, 92, 0, 0))
before = termios.tcgetattr(slave)
config = Path.cwd() / "session.yaml"
env = dict(PATH=os.environ["PATH"], HOME=os.getcwd(), OPENKART_CONFIG=str(config),
           NO_COLOR="1", TERM="xterm-256color")
child = subprocess.Popen([sys.argv[1]], env=env, stdin=slave, stdout=slave, stderr=slave)


def screen(keys, *labels):
    if keys:
        os.write(master, keys.encode())
    data = bytearray()
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        if select.select([master], [], [], 0.1)[0]:
            data.extend(os.read(master, 65536))
        elif child.poll() is not None:
            break
        elif all(label.encode() in data for label in labels):
            return
    raise AssertionError((labels, data[-1024:]))


try:
    screen("", "输入资源目录", "回车确认")
    if len(sys.argv) > 2:
        screen(sys.argv[2] + "\r", "仅本次使用")
        screen("\r", "主菜单", "自由比赛")
        screen("\r", "开始比赛")
        screen("\r", "主题", "难度")
        screen("village_R01", "高速公路")
        screen("\r", "高速公路", "开始比赛")
        screen("\x1b[B\r", "车系", "竞速", "道具")
        screen("cotton4", "棉花糖")
        screen("\r", "高速公路", "棉花糖", "开始比赛")
        screen("5", "输入正整数")
        screen("3\r", "高速公路", "棉花糖", "开始比赛")
        screen("\x1b[3~", "已撤销", "棉花糖")
        screen("6", "胎印", "护目镜")
        screen("\r", "黄金沙痕印迹")
        screen("黄金沙痕\r", "黄金沙痕印迹", "护目镜")
        screen("\x1b", "保存为默认", "将所选装备写入档案")
        screen("\x1b", "主菜单")
        screen("4", "快速竞速赛", "快速道具赛")
        screen("\x1b", "主菜单")
    os.write(master, b"\x1b")
    assert child.wait(timeout=10) == 0
    assert termios.tcgetattr(slave) == before
    assert not config.exists()
finally:
    if child.poll() is None:
        child.kill()
        child.wait()
    os.close(master)
    os.close(slave)
