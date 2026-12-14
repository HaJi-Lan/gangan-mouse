"""Prepare a portable Windows Python runtime from the active Python 3.14 install."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

from package_release import PYTHON_INSTALL_EXCLUDES, copy_tree


ROOT = Path(__file__).resolve().parents[1]
PYTHON_RUNTIME = (3, 14)


def run(command, **kwargs):
    subprocess.run(command, check=True, **kwargs)


def prepare(destination, git_root=None):
    if sys.platform != 'win32':
        raise RuntimeError('The portable toolkit can only be prepared on Windows.')
    if sys.version_info[:2] != PYTHON_RUNTIME:
        raise RuntimeError(f'Python {PYTHON_RUNTIME[0]}.{PYTHON_RUNTIME[1]} is required.')
    if destination.exists():
        raise RuntimeError(f'Destination already exists: {destination}')

    python_root = Path(sys.base_prefix).resolve()
    toolkit = destination / 'toolkit'
    copy_tree(python_root, toolkit, PYTHON_INSTALL_EXCLUDES)

    if git_root is None:
        git_executable = shutil.which('git.exe') or shutil.which('git')
        if not git_executable:
            raise RuntimeError('Git for Windows is required on PATH.')
        git_root = Path(git_executable).resolve().parent.parent
    if not (git_root / 'cmd/git.exe').is_file():
        raise RuntimeError(f'Incomplete Git for Windows installation: {git_root}')
    shutil.copytree(git_root, toolkit / 'Git')

    shutil.copy2(ROOT / 'requirements-in.txt', destination / 'requirements-in.txt')
    shutil.copy2(ROOT / 'requirements.txt', destination / 'requirements.txt')

    python = toolkit / 'python.exe'
    site_packages = toolkit / 'Lib/site-packages'
    run([
        str(python), '-m', 'pip', 'install', '--disable-pip-version-check',
        '--no-compile', '--target', str(site_packages),
        '-r', str(destination / 'requirements.txt'),
    ], cwd=ROOT)
    run([str(python), '-m', 'pip', 'check'], cwd=ROOT)

    environment = dict(os.environ, PYTHONPATH=str(ROOT))
    run([
        str(python), '-c',
        'import cv2, numpy, onnxruntime, rapidocr; '
        'from module.device import pkg_resources; '
        'from module.device.emulator_device import EmulatorDevice; '
        'from module.device.method.scrcpy.core import ScrcpyCore; '
        'from module.ocr.ppocr import TextSystem; '
        'from module.ocr.rpc import OcrServer, ModelProxy; '
        'image = numpy.zeros((48, 192, 3), dtype=numpy.uint8); '
        'model = TextSystem(); model.ocr_single_line(image); model.detect_and_ocr(image); '
        'assert cv2.__version__ and onnxruntime.__version__ and rapidocr.RapidOCR',
    ], cwd=ROOT, env=environment)

    models = toolkit / 'Lib/site-packages/rapidocr/models'
    for model in ('PP-OCRv6_det_small.onnx', 'PP-OCRv6_rec_small.onnx'):
        if not (models / model).is_file():
            raise RuntimeError(f'RapidOCR model is missing from the installed package: {model}')

    print(f'Prepared Python {sys.version_info.major}.{sys.version_info.minor} runtime at {destination}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--git-root', type=Path, help='Extracted Git for Windows or MinGit directory')
    args = parser.parse_args()
    prepare(args.destination.resolve(), args.git_root)
