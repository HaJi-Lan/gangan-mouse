# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
from pydantic import BaseModel, Field

from tasks.Component.config_base import ConfigBase, DateTime

class SimpleTidy(BaseModel):
    # 贪吃鬼和招财猫
    enable_greed: bool = Field(default=True, description="是否启用贪吃鬼")
    enable_maneki: bool = Field(default=True, description="是否启用奉纳")


class SoulsTidy(ConfigBase):
    overflow_requested_at: DateTime | None = None
    simple_tidy: SimpleTidy = Field(default_factory=SimpleTidy)

