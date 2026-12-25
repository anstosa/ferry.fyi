"""Check restartable development custody without credentials or Docker effects."""

import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import MagicMock, patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('ticket_dev', ROOT / 'scripts/start-ticket-email-dev.py')
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


# lock down the local supervisor's nonsecret orchestration contract
class DevelopmentSupervisorTest(unittest.TestCase):
    # browser environment keys must not carry native or mail authority
    def test_public_keys_exclude_private_authority(self):
        forbidden = {'AUTH0_SERVER_SECRET', 'AUTH0_SERVER_ID', 'WSDOT_API_KEY',
                     'TICKET_EMAIL_REPLAY_SECRET', 'TICKET_EMAIL_INGRESS_SECRET',
                     'TICKET_EMAIL_FORWARD_EMAIL_PASSWORD'}
        self.assertTrue(forbidden.isdisjoint(MODULE.PUBLIC_KEYS))

    # env files are private and reject injected docker assignments
    def test_env_file_permissions_and_framing(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'native.env'
            MODULE.write_env(path, {'SAFE': 'synthetic-value'})
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertEqual(path.read_text(), 'SAFE=synthetic-value\n')
            with self.assertRaises(RuntimeError):
                MODULE.write_env(path, {'SAFE': 'line\nINJECTED=value'})

    # custody processes must survive the bootstrap shell and frontend restarts
    def test_restartable_owned_containers(self):
        with patch.object(MODULE, 'inspect', return_value=None), patch.object(MODULE.subprocess, 'run') as run:
            MODULE.start('synthetic-owner', 'synthetic-image', ['--read-only'])
            command = run.call_args.args[0]
            self.assertIn('--restart', command)
            self.assertIn('unless-stopped', command)
            self.assertIn(MODULE.LABEL, command)
            self.assertNotIn('--rm', command)

    # the public frontend may read only the pinned public certificate
    def test_frontend_mount_excludes_native_secrets(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            (state / 'ports.json').write_text('{"native":4041}')
            metadata = [
                {'State': {'Running': True}},
                None,
            ]
            with patch.object(MODULE, 'STATE', state), patch.object(MODULE, 'inspect', side_effect=metadata), patch.object(MODULE, 'wait_custody'), patch.object(MODULE, 'start') as start, patch.object(MODULE.subprocess, 'run'):
                image = 'sha256:' + '0' * 64
                MODULE.client({'AUTH0_CLIENT_ID': 'synthetic-public-id', 'AUTH0_SERVER_SECRET': 'never-public'},
                              False, image, 'http://172.20.0.2:4040')
                arguments = start.call_args.args[2]
                self.assertIn(f'{state / "server.crt"}:/ticket-dev/server.crt:ro', arguments)
                self.assertEqual(arguments.count('-v'), 1)
                self.assertIn('--read-only', arguments)
                self.assertIn('--cap-drop=ALL', arguments)
                self.assertIn('1000:1000', arguments)
                self.assertEqual(start.call_args.args[1], image)
                self.assertEqual(start.call_args.args[3], [
                    'node', 'node_modules/vite/bin/vite.js', 'preview',
                    '--config', 'client/vite.config.ts', '--port', '4040',
                    '--strictPort', '--host', '127.0.0.1'
                ])
                public = (state / 'client.env').read_text()
                self.assertNotIn('AUTH0_SERVER_SECRET', public)
                self.assertIn('TICKET_EMAIL_SETUP_ENABLED=0', public)
                self.assertIn('TICKET_PDF_UPLOAD_ENABLED=1', public)

    # frontend artifact updates must keep the original compatibility owner unchanged
    def test_frontend_image_rollout_retains_api_owner(self):
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(MODULE, 'STATE', Path(directory)), patch.object(MODULE, 'require_node_available'), patch.object(MODULE, 'client_image', side_effect=['base-image', 'client-image']) as image, patch.object(MODULE, 'compatibility_api_origin', return_value='http://172.20.0.2:4040') as api, patch.object(MODULE, 'inspect', return_value=None), patch.object(MODULE, 'local_environment', return_value={}), patch.object(MODULE, 'client') as client, patch('sys.argv', ['ticket-dev', '--publish-setup', '--client-image', 'new-artifacts']):
                MODULE.main()
                api.assert_called_once_with('base-image')
                self.assertEqual(image.call_args_list[-1].args, ('new-artifacts',))
                client.assert_called_once_with({}, True, 'client-image', 'http://172.20.0.2:4040')

    # quarantine must stop the python supervisor before it loads any credentials
    def test_quarantine_precedes_environment(self):
        with tempfile.TemporaryDirectory() as directory:
            private = Path(directory)
            (private / 'dev-node-quarantine.json').write_text('{}')
            with patch.object(MODULE, 'PRIVATE', private), patch.object(MODULE, 'client_image') as image, patch.object(MODULE, 'local_environment') as environment, patch('sys.argv', ['ticket-dev', '--publish-setup']):
                with self.assertRaisesRegex(RuntimeError, 'quarantined'):
                    MODULE.main()
                image.assert_not_called()
                environment.assert_not_called()

    # the shell wrapper must not execute even the local environment file
    def test_compose_quarantine_precedes_environment(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            private = home / '.config' / 'ferry-fyi'
            private.mkdir(parents=True)
            (private / 'dev-node-quarantine.json').write_text('{}')
            (home / '.envrc').write_text('touch sourced-local-environment\n')
            result = subprocess.run(['/bin/bash', str(ROOT / 'scripts/dev-compose.sh'), 'config'],
                                    cwd=home, env={'HOME': str(home), 'PATH': '/usr/bin:/bin'},
                                    capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('quarantined', result.stderr)
            self.assertFalse((home / 'sourced-local-environment').exists())

    # a legacy image remains blocked even when its container has been renamed
    def test_compose_preserves_legacy_node_containers(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            (home / '.envrc').write_text('touch sourced-local-environment\n')
            docker = home / 'docker'
            docker.write_text(
                '#!/bin/sh\n'
                'case "$1 $2" in\n'
                '  "container ls") if [ "$4" = --filter ]; then printf "%s" "$TEST_DOCKER_VOLUME_CONSUMER"; else printf "%s\\n" "$TEST_DOCKER_CONTAINER"; fi;;\n'
                '  "container inspect") [ "$5" = synthetic-container ] || exit 88; echo synthetic-image;;\n'
                '  "image inspect") [ "$5" = synthetic-image ] || exit 89; echo "$TEST_DOCKER_BOUNDARY";;\n'
                '  *) touch invoked-compose;;\n'
                'esac\n'
            )
            docker.chmod(0o700)
            # cover exact names and the project labels that survive renaming
            for row in ('synthetic-container|ferryfyi-server-1||',
                        'synthetic-container|ferry-api-evidence|ferryfyi|server'):
                with self.subTest(row=row):
                    result = subprocess.run(
                        ['/bin/bash', str(ROOT / 'scripts/dev-compose.sh'), 'up'],
                        cwd=home, env={'HOME': str(home), 'PATH': f'{home}:/usr/bin:/bin',
                                       'TEST_DOCKER_CONTAINER': row, 'TEST_DOCKER_BOUNDARY': '1'},
                        capture_output=True, text=True
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn('preserved', result.stderr)
                    self.assertFalse((home / 'sourced-local-environment').exists())
                    self.assertFalse((home / 'invoked-compose').exists())
            # only the declared hardened image permits the checked wrapper to proceed
            result = subprocess.run(
                ['/bin/bash', str(ROOT / 'scripts/dev-compose.sh'), 'config'],
                cwd=home, env={'HOME': str(home), 'PATH': f'{home}:/usr/bin:/bin',
                               'TEST_DOCKER_CONTAINER': row, 'TEST_DOCKER_BOUNDARY': '2'},
                capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((home / 'sourced-local-environment').exists())
            self.assertTrue((home / 'invoked-compose').exists())

    # a volume consumer is blocked independently of its image and compose labels
    def test_compose_preserves_unlabelled_volume_consumer(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            (home / '.envrc').write_text('touch sourced-local-environment\n')
            docker = home / 'docker'
            docker.write_text('#!/bin/sh\n[ "$5" = volume=ferryfyi_app-node-modules ] || exit 90\necho volume-consumer\n')
            docker.chmod(0o700)
            result = subprocess.run(
                ['/bin/bash', str(ROOT / 'scripts/dev-compose.sh'), 'up'],
                cwd=home, env={'HOME': str(home), 'PATH': f'{home}:/usr/bin:/bin'},
                capture_output=True, text=True
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('volume containers are preserved', result.stderr)
            self.assertFalse((home / 'sourced-local-environment').exists())

    # reject same-name nodes that do not match the selected immutable image
    def test_proxy_rejects_legacy_api(self):
        image = 'sha256:' + '0' * 64
        server = {
            'Image': image,
            'Config': {'User': '1000:1000', 'Labels': {MODULE.NODE_BOUNDARY_LABEL: '2'}},
            'HostConfig': {'ReadonlyRootfs': True, 'CapDrop': ['ALL']},
            'State': {'Running': True},
            'Mounts': [],
            'NetworkSettings': {'Networks': {'ferryfyi_default': {'IPAddress': '172.20.0.2'}}}
        }
        with patch.object(MODULE, 'inspect', return_value=server):
            self.assertEqual(MODULE.compatibility_api_origin(image), 'http://172.20.0.2:4040')
            server['Mounts'] = [{'Type': 'volume', 'Name': 'synthetic-legacy-volume'}]
            with self.assertRaisesRegex(RuntimeError, 'hardened'):
                MODULE.compatibility_api_origin(image)

    # never remove a client which might be evidence from the old writable stack
    def test_legacy_client_is_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            (state / 'ports.json').write_text('{"native":4041}')
            metadata = [{'State': {'Running': True}},
                        {'Config': {'Labels': {'fyi.ferry.ticket-email-dev': '1'}}}]
            with patch.object(MODULE, 'STATE', state), patch.object(MODULE, 'inspect', side_effect=metadata), patch.object(MODULE, 'wait_custody'), patch.object(MODULE.subprocess, 'run') as docker:
                with self.assertRaisesRegex(RuntimeError, 'preserved'):
                    MODULE.client({}, False, 'sha256:' + '0' * 64, 'http://172.20.0.2:4040')
                docker.assert_not_called()
                self.assertFalse((state / 'client.env').exists())

    # physical custody stays observable when new-message admission is paused
    def test_custody_probe_requires_exact_owner_response(self):
        good = MagicMock()
        good.__enter__.return_value.status = 200
        good.__enter__.return_value.read.return_value = b'ready'
        with patch.object(MODULE.ssl, 'create_default_context'), patch.object(MODULE.urllib.request, 'urlopen', return_value=good) as request:
            MODULE.wait_custody(4041)
            self.assertEqual(request.call_args.args[0], 'https://127.0.0.1:4041/__ticket-email-custody')

    # a generic health page must not be mistaken for physical scheduler ownership
    def test_custody_probe_rejects_wrong_response(self):
        wrong = MagicMock()
        wrong.__enter__.return_value.status = 200
        wrong.__enter__.return_value.read.return_value = b'healthy'
        with patch.object(MODULE.ssl, 'create_default_context'), patch.object(MODULE.urllib.request, 'urlopen', return_value=wrong), patch.object(MODULE.time, 'sleep'):
            with self.assertRaisesRegex(RuntimeError, 'custody'):
                MODULE.wait_custody(4041)

    # existing services must not be implicitly replaced during a repeated bootstrap
    def test_existing_container_fails_closed(self):
        with patch.object(MODULE, 'inspect', return_value={'Id': 'synthetic'}), patch.object(MODULE.subprocess, 'run') as run:
            with self.assertRaises(RuntimeError):
                MODULE.start('synthetic-owner', 'synthetic-image', [])
            run.assert_not_called()


# standalone execution is scoped to these local fixtures only
if __name__ == '__main__':
    unittest.main()
