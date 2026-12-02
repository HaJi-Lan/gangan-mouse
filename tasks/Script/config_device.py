from pydantic import BaseModel


class Device(BaseModel):
    # The original title filter remains readable in profiles saved before window binding.
    handle: str = ''
