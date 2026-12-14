"""Real linked worktrees and disposable Cargo output only."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name('release-target')


class Release(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.base, self.tree = root / 'integration', root / 'ticket'
        self.base.mkdir()
        self.git('init', '-q', '-b', 'integration')
        (self.base / '.gitignore').write_text('/target/\n/desktop/src-tauri/target/\n')
        self.git('add', '.gitignore')
        self.git('commit', '-qm', 'base')
        self.sha = self.git('rev-parse', 'HEAD')
        self.git('worktree', 'add', '-qb', 'ticket', str(self.tree))
        self.folder = self.tree / 'target'
        self.folder.mkdir()
        self.file = self.folder / 'artifact'
        self.file.write_text('fixture')

    def git(self, *args):
        return subprocess.check_output(
            ['git', '-c', 'user.name=Tester', '-c', 'user.email=test@example.org', *args],
            cwd=self.base, text=True).strip()

    def check(self, *extra, ok=False, path=None, branch='ticket', sha=None, target='target', env=None):
        r = subprocess.run([sys.executable, str(SCRIPT), str(path or self.tree), branch,
                            sha or self.sha, target, *extra], cwd=self.base, text=True,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env)
        self.assertEqual(r.returncode, 0 if ok else 1, r.stdout)
        return r.stdout.strip().split()[-1]

    def test_preview_and_clean_only_selected_target(self):
        desktop = 'desktop/src-tauri/target'
        (self.tree / desktop).mkdir(parents=True)
        (self.tree / desktop / 'a').touch()
        token = self.check(ok=True, target=desktop)
        self.assertTrue((self.tree / desktop).exists())
        self.check('--release', token, ok=True, target=desktop)
        self.assertFalse((self.tree / desktop).exists())
        self.assertTrue(self.file.exists())
        self.check('--release', self.check(ok=True), ok=True)
        self.assertFalse(self.folder.exists())
        self.assertTrue(self.tree.is_dir())

    def test_wrong_tree_branch_commit_and_ancestry(self):
        self.check(path=self.base, branch='integration')
        self.check(branch='integration')
        self.check(sha=self.sha[:8])
        self.check(path=self.folder)
        self.check(target='../ticket/target')
        self.check(env=dict(os.environ, GIT_WORK_TREE=str(self.base)))
        self.git('-C', str(self.tree), 'commit', '--allow-empty', '-qm', 'unmerged')
        self.check()
        self.check(sha=self.git('-C', str(self.tree), 'rev-parse', 'HEAD'))
        self.assertTrue(self.file.exists())

    def test_changed_or_occupied(self):
        token = self.check(ok=True)
        with self.file.open():
            self.check('--release', token)
        self.file.write_text('changed')
        self.check('--release', token)
        (self.tree / 'untracked').touch()
        self.check()
        self.assertTrue(self.file.exists())

    def test_links_and_special_files(self):
        alias = self.base.parent / 'alias'
        alias.symlink_to(self.tree)
        self.check(path=alias)
        os.mkfifo(self.folder / 'pipe')
        self.check()
        (self.folder / 'pipe').unlink()
        (self.folder / 'link').symlink_to(self.base)
        self.check()
        original = self.tree / 'original'
        self.folder.rename(original)
        self.folder.symlink_to(original)
        self.check()
        self.assertTrue(self.file.exists())

    def test_tracked(self):
        self.git('-C', str(self.tree), 'add', '-f', 'target/artifact')
        self.git('-C', str(self.tree), 'commit', '-qm', 'tracked')
        self.git('merge', '--ff-only', 'ticket')
        self.check(sha=self.git('rev-parse', 'HEAD'))
        self.assertTrue(self.file.exists())

    def test_inconclusive_inspection_and_nested_boundary(self):
        token = self.check(ok=True)
        fake = self.base.parent / 'lsof'
        env = dict(os.environ, PATH=str(fake.parent) + ':' + os.environ['PATH'])
        for command in ('echo p123', 'echo error >&2', 'exit 2'):
            fake.write_text('#!/bin/sh\n' + command + '\nexit 1\n')
            fake.chmod(0o700)
            self.check('--release', token, env=env)
        (self.folder / '.git').mkdir()
        self.check()
        self.assertTrue(self.file.exists())

    def test_mount_or_nonignored_target(self):
        import runpy
        from unittest.mock import patch
        from types import SimpleNamespace
        args = SimpleNamespace(worktree=self.tree, branch='ticket', commit=self.sha,
                               target='target', release=True)
        with patch.object(Path, 'is_mount', return_value=True):
            with self.assertRaisesRegex(ValueError, 'Mounted'):
                runpy.run_path(str(SCRIPT))['inventory'](args)
        (self.tree / '.gitignore').write_text('')
        self.git('-C', str(self.tree), 'commit', '-qam', 'not ignored')
        self.git('merge', '--ff-only', 'ticket')
        self.check(sha=self.git('rev-parse', 'HEAD'))
        self.assertTrue(self.file.exists())
