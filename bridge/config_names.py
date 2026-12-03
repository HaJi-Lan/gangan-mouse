"""Names shared by the desktop configuration and annotator entry points."""
import re


_RESERVED = {'template', 'con', 'prn', 'aux', 'nul'} | {
    f'{prefix}{index}' for prefix in ('com', 'lpt') for index in range(1, 10)
}


def valid_config_name(name):
    return (isinstance(name, str) and name.casefold() not in _RESERVED
            and re.fullmatch(r'[A-Za-z0-9_\-\u3400-\u4DBF\u4E00-\u9FFF]{1,64}', name) is not None)


def list_configs(directory):
    return sorted(path.stem for path in directory.glob('*.json')
                  if valid_config_name(path.stem) and path.is_file() and not path.is_symlink())
