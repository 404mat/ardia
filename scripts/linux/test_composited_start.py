import importlib.machinery
import importlib.util
import os
import signal
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPT = Path(__file__).resolve().parent / 'composited-start'


def load():
    loader = importlib.machinery.SourceFileLoader('composited_start', str(SCRIPT))
    spec = importlib.util.spec_from_loader('composited_start', loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


class Recorder:
    def __init__(self):
        self.events = []
        self.real_kill = os.kill
        self.real_waitpid = os.waitpid

    def kill(self, pid, number):
        self.events.append(('kill', pid, number))
        return self.real_kill(pid, number)

    def waitpid(self, pid, options):
        done, status = self.real_waitpid(pid, options)
        if done > 0:
            self.events.append(('reaped', done, status))
        return done, status

    def signalled_after_reaping(self):
        reaped = set()
        late = []
        for event in self.events:
            if event[0] == 'reaped':
                reaped.add(event[1])
            elif event[1] in reaped:
                late.append(event)
        return late


class CompositedStartTest(unittest.TestCase):
    def setUp(self):
        self.module = load()
        self.saved = {number: signal.getsignal(number) for number in self.module.FORWARDED}
        self.folder = Path(tempfile.mkdtemp(prefix='composited-start-test-'))
        self.addCleanup(lambda: __import__('shutil').rmtree(self.folder, ignore_errors=True))
        self.bin = self.folder / 'bin'
        self.bin.mkdir()
        self.display = self.folder / 'display'
        self.display.mkdir()
        (self.display / 'screen').write_text('0')
        self.owner = self.display / 'owner'
        self.launched = self.folder / 'launched'

    def tearDown(self):
        for number, handler in self.saved.items():
            signal.signal(number, handler)

    def executable(self, path, body):
        path.write_text('#!/bin/sh\n' + body.replace('OWNED', str(self.owner)).replace('LAUNCHED', str(self.launched)) + '\n')
        path.chmod(0o755)

    def run_wrapper(self, compositor, launcher):
        self.executable(self.bin / 'xcompmgr', compositor)
        command = self.folder / 'launcher'
        self.executable(command, launcher)
        recorder = Recorder()
        environment = {
            'PATH': f"{self.bin}:{os.environ.get('PATH', '')}",
            'COMPOSITED_START_FAKE_DISPLAY': str(self.display),
            'COMPOSITED_START_SECONDS': '5',
        }
        with mock.patch.dict(os.environ, environment), \
                mock.patch('os.kill', side_effect=recorder.kill), \
                mock.patch('os.waitpid', side_effect=recorder.waitpid):
            status = self.module.main([str(command)])
        return status, recorder

    def test_a_compositor_that_dies_before_it_is_ready_is_never_signalled_after_it_is_reaped(self):
        status, recorder = self.run_wrapper('exit 1', 'exit 0')
        self.assertEqual(status, self.module.NO_COMPOSITOR)
        self.assertTrue(any(event[0] == 'reaped' for event in recorder.events))
        self.assertEqual(recorder.signalled_after_reaping(), [])

    def test_a_compositor_lost_mid_run_is_never_signalled_after_it_is_reaped(self):
        status, recorder = self.run_wrapper(
            ': > OWNED\nfor attempt in $(seq 1 400); do [ -s LAUNCHED ] && exit 0; sleep 0.025; done\nexit 0',
            'echo $$ > LAUNCHED\nexec sleep 30',
        )
        self.assertEqual(status, self.module.COMPOSITOR_LOST)
        self.assertEqual(recorder.signalled_after_reaping(), [])
        self.assertIsNone(self.module.STATE.compositor)
        self.assertIsNone(self.module.STATE.child)

    def test_a_compositor_that_dies_as_the_command_ends_is_never_signalled_after_it_is_reaped(self):
        status, recorder = self.run_wrapper(
            ': > OWNED\nfor attempt in $(seq 1 400); do [ -s LAUNCHED ] && exit 0; sleep 0.025; done\nexit 0',
            'echo $$ > LAUNCHED\nsleep 0.3',
        )
        self.assertIn(status, (0, self.module.COMPOSITOR_LOST))
        self.assertEqual(recorder.signalled_after_reaping(), [])

    def test_a_running_compositor_is_stopped_once_and_reaped(self):
        status, recorder = self.run_wrapper(': > OWNED\nexec sleep 30', 'exit 0')
        self.assertEqual(status, 0)
        kills = [event for event in recorder.events if event[0] == 'kill']
        self.assertEqual(len(kills), 1)
        self.assertIn(('reaped', kills[0][1]), [(event[0], event[1]) for event in recorder.events])
        self.assertEqual(recorder.signalled_after_reaping(), [])

    def test_a_reused_compositor_that_restarts_while_the_command_runs_fails_the_launch(self):
        self.owner.write_text('')
        status, recorder = self.run_wrapper('exit 1', f': > {self.display / "changed"}\nexit 0')
        self.assertEqual(status, self.module.COMPOSITOR_LOST)
        self.assertFalse(any(event[0] == 'kill' for event in recorder.events))


if __name__ == '__main__':
    unittest.main()
