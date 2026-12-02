# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
from pydantic import BaseModel, Field


class Desktop(BaseModel):
    """Settings for the Windows game client."""

    enable: bool = Field(default=True, description='desktop_enable_help')
    # 游戏安装目录（含 bin\onmyoji.exe 或 Launch.exe 的根目录），留空自动查找
    game_path: str = Field(default='', description='game_path_help')
    # 多开账号隔离：实例档案目录，每个配置一个
    profile_dir: str = Field(default='', description='profile_dir_help')
    # 由执行面板保存的 HWND、PID 和进程创建时间。
    window_target: str = ''
    # 多开时自动摆放窗口位置，格式 "x,y"（如 0,0 / 660,0）；留空 = 不移动
    window_pos: str = Field(default='', description='window_pos_help')
    # 自定义窗口标题：绑定时改窗口标题，仅用于多开时在任务栏区分实例。
    # 留空 = 不改；识别与点击不依赖标题
    window_title: str = Field(default='', description='window_title_help')
    # Restart 遇到桌面客户端时，窗口存在也强制重启（杀进程重拉）
    restart_when_window_exists: bool = Field(
        default=False, description='restart_when_window_exists_help')
