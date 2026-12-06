# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
from pydantic import BaseModel, Field

from tasks.Component.config_base import ConfigBase


class HarvestConfig(BaseModel):
    # 默认启用
    enable: bool = Field(default=True, description='harvest_enable_help')
    # 庭院事务
    enable_courtyard_affairs: bool = Field(default=True)
    # 邮件
    enable_mail: bool = Field(default=True)


class LoginCharacterConfig(BaseModel):
    # 同账号同服务器多个角色时,需要登录的角色名/服务器名
    character: str = Field(default="")


class Restart(ConfigBase):
    harvest_config: HarvestConfig = Field(default_factory=HarvestConfig)
    login_character_config: LoginCharacterConfig = Field(default_factory=LoginCharacterConfig)
