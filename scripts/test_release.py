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
        self.env = dict(PATH=os.environ['PATH'], HOME=str(root), GIT_CONFIG_NOSYSTEM='1')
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
            cwd=self.base, env=self.env, text=True).strip()

    def check(self, *extra, ok=False, path=None, branch='ticket', sha=None, target='target', env=None, reason=None):
        r = subprocess.run([sys.executable, str(SCRIPT), 'integration', str(path or self.tree), branch,
                            sha or self.sha, target, *extra], cwd=self.base, text=True,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env or self.env)
        self.assertEqual(r.returncode, 0 if ok else 1, r.stdout)
        if reason:
            self.assertIn(reason, r.stdout)
        if ok and not extra:
            token = r.stdout.strip().split()[-1]
            self.assertRegex(token, r'^[0-9a-f]{64}$')
            return token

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
        self.check(env=dict(self.env, GIT_WORK_TREE=str(self.base)))
        self.git('-C', str(self.tree), 'commit', '--allow-empty', '-qm', 'unmerged')
        self.check()
        self.check(sha=self.git('-C', str(self.tree), 'rev-parse', 'HEAD'))
        self.assertTrue(self.file.exists())

    def test_changed_or_occupied(self):
        token = self.check(ok=True)
        with self.file.open():
            self.check('--release', token, reason='Open files or inconclusive')
        self.file.write_text('changed')
        self.check('--release', token)
        (self.tree / 'untracked').touch()
        self.check()
        self.assertTrue(self.file.exists())

    def npm_link(self):
        modules = self.folder / 'review-desktop/src/desktop/node_modules'
        command = modules / '.bin/esbuild'
        binary = modules / 'esbuild/bin/esbuild'
        for path in (binary, command):
            path.parent.mkdir(parents=True)
        binary.write_text('esbuild')
        command.symlink_to('../esbuild/bin/esbuild')
        return command

    def test_npm_link_is_a_leaf_and_replacement_requires_a_new_preview(self):
        link = self.npm_link()
        token = self.check(ok=True, reason='../esbuild/bin/esbuild')
        link.unlink()
        link.symlink_to('../../../../../artifact')
        self.check('--release', token, reason='Preview or handoff changed')
        self.assertTrue(self.file.exists())
        self.check('--release', self.check(ok=True), ok=True)
        self.assertFalse(self.folder.exists())

    def test_escaping_link_after_preview_preserves_external_file(self):
        outside = self.tree.parent / 'evidence'
        outside.write_text('keep')
        link = self.npm_link()
        token = self.check(ok=True)
        link.unlink()
        link.symlink_to(os.path.relpath(outside, link.parent))
        self.check('--release', token, reason='Link or special file')
        self.assertTrue(self.file.exists())
        self.assertTrue(link.is_symlink())
        self.assertEqual(outside.read_text(), 'keep')

    def test_link_must_name_a_regular_file_without_crossing_another_link(self):
        alias = self.folder / 'alias'
        link = self.folder / 'link'
        alias.symlink_to('artifact')
        for name in ('artifact/', 'artifact/.', 'alias', 'alias/../artifact'):
            link.symlink_to(name)
            self.check(reason='Link or special file')
            link.unlink()
        self.assertTrue(self.file.exists())

    def test_links_and_special_files(self):
        alias = self.base.parent / 'alias'
        alias.symlink_to(self.tree)
        self.check(path=alias)
        os.mkfifo(self.folder / 'pipe')
        self.check(reason='Link or special file')
        (self.folder / 'pipe').unlink()
        (self.folder / 'link').symlink_to(self.base)
        self.check(reason='Link or special file')
        original = self.tree.parent / 'original'
        self.folder.rename(original)
        self.folder.symlink_to(original)
        self.check(reason='Linked target path')
        self.assertTrue(self.file.exists())

    def test_tracked(self):
        self.git('-C', str(self.tree), 'add', '-f', 'target/artifact')
        self.git('-C', str(self.tree), 'commit', '-qm', 'tracked')
        self.git('merge', '--ff-only', 'ticket')
        self.check(sha=self.git('rev-parse', 'HEAD'), reason='Tracked files')
        self.assertTrue(self.file.exists())

    def test_inconclusive_inspection_and_nested_boundary(self):
        token = self.check(ok=True)
        fake = self.base.parent / 'lsof'
        env = dict(self.env, PATH=str(fake.parent) + ':' + os.environ['PATH'])
        for command in ('echo p123', 'echo error >&2', 'exit 2'):
            fake.write_text('#!/bin/sh\n' + command + '\nexit 1\n')
            fake.chmod(0o700)
            self.check('--release', token, env=env or self.env)
        (self.folder / '.git').mkdir()
        self.check()
        self.assertTrue(self.file.exists())

    def test_mount_or_nonignored_target(self):
        import runpy
        from unittest.mock import patch
        from types import SimpleNamespace
        args = SimpleNamespace(worktree=self.tree, branch='ticket', integration='integration', commit=self.sha,
                               target='target', release=True)
        with patch.object(Path, 'is_mount', return_value=True):
            with self.assertRaisesRegex(ValueError, 'Mounted'):
                runpy.run_path(str(SCRIPT))['inventory'](args)
        self.file.unlink()
        (self.tree / '.gitignore').write_text('')
        self.git('-C', str(self.tree), 'commit', '-qam', 'not ignored')
        self.git('merge', '--ff-only', 'ticket')
        self.check(sha=self.git('rev-parse', 'HEAD'), reason='Unexpected preview')
        self.assertTrue(self.folder.exists())

    def test_wrong_integration_branch(self):
        token = self.check(ok=True)
        self.git('switch', '-qc', 'other')
        self.check('--release', token, reason='Unexpected integration branch')
        self.assertTrue(self.file.exists())
