#!/usr/bin/env python3
"""Provision restartable local mail custody without replacing the production API."""

import argparse
import ipaddress
import json
import os
from pathlib import Path
import re
import shutil
import shlex
import ssl
import subprocess
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
PRIVATE = Path.home() / '.config/ferry-fyi'
STATE = PRIVATE / 'ticket-email-dev'
LABEL = 'fyi.ferry.ticket-email-dev=1'
NODE_IMAGE = 'ferry-fyi-local-app-hardened'
NODE_BOUNDARY_LABEL = 'fyi.ferry.dev-node-boundary'
PUBLIC_KEYS = (
    'AUTH0_CLIENT_AUDIENCE', 'AUTH0_CLIENT_ID', 'AUTH0_CLIENT_REDIRECT',
    'AUTH0_DEV_POPUP_REDIRECT', 'AUTH0_DOMAIN', 'FIREBASE_API_KEY',
    'FIREBASE_APP_ID', 'FIREBASE_PROJECT_ID', 'FIREBASE_SENDER_ID',
    'FIREBASE_VAPID_KEY', 'MAPBOX_ACCESS_TOKEN', 'RELEASE_VERSION',
    'REVENUECAT_ANDROID_PUBLIC_API_KEY', 'REVENUECAT_IOS_PUBLIC_API_KEY',
    'REVENUECAT_WEB_PUBLIC_API_KEY'
)


# stop before reading or loading any credentials during incident recovery
def require_node_available():
    quarantine = PRIVATE / 'dev-node-quarantine.json'
    if quarantine.exists() or quarantine.is_symlink():
        raise RuntimeError('development Node stack is quarantined; complete incident recovery first')


# validate the baked source image and pin its immutable id for docker run
def client_image(name=NODE_IMAGE):
    result = subprocess.run(['docker', 'image', 'inspect', name], capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError('build the hardened development Node image first')
    image, = json.loads(result.stdout)
    config = image['Config']
    if (config.get('User') != 'node' or
            (config.get('Labels') or {}).get(NODE_BOUNDARY_LABEL) != '2' or
            not re.fullmatch(r'sha256:[a-f0-9]{64}', image['Id'])):
        raise RuntimeError('development Node image does not match the hardened boundary')
    return image['Id']


# keep credentials in captured memory rather than logs or command arguments
def local_environment():
    raw = subprocess.check_output(['bash', '-c', 'set -a; source ./.envrc; env -0'], cwd=ROOT)
    return dict(entry.decode().split('=', 1) for entry in raw.split(b'\0') if b'=' in entry)


# accept only dedicated mail secrets and never copy the outbound password
def mail_secrets():
    result = {}
    for line in (PRIVATE / 'ticket-email-runtime.env').read_text().splitlines():
        # ignore nonassignments without evaluating shell code
        if line.strip() and not line.lstrip().startswith('#') and '=' in line:
            key, value = line.split('=', 1)
            if key.strip() in ('TICKET_EMAIL_INGRESS_SECRET', 'TICKET_EMAIL_REPLAY_SECRET'):
                parts = shlex.split(value, comments=True)
                if len(parts) != 1 or not 32 <= len(parts[0]) <= 512:
                    raise RuntimeError('invalid local mail secret')
                result[key.strip()] = parts[0]
    if len(result) != 2:
        raise RuntimeError('missing local mail secrets')
    return result


# write protected docker environment files without shell interpolation
def write_env(path, values):
    if any('\n' in value or '\r' in value for value in values.values()):
        raise RuntimeError('multiline development environment value')
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, 'w') as file:
        file.write(''.join(f'{key}={value}\n' for key, value in values.items()))


# restrict container management to exact names carrying our ownership label
def inspect(name, required=True):
    result = subprocess.run(['docker', 'inspect', name], capture_output=True, text=True)
    if result.returncode:
        if required:
            raise RuntimeError('required development container is absent')
        return None
    return json.loads(result.stdout)[0]


# start only new containers and preserve their restart policy across shell exit
def start(name, image, arguments, command=()):
    if inspect(name, False):
        raise RuntimeError(f'development container already exists: {name}')
    subprocess.run(['docker', 'run', '-d', '--name', name, '--label', LABEL,
                    '--restart', 'unless-stopped', *arguments, image, *command],
                   check=True, stdout=subprocess.DEVNULL)


# establish an exact loopback trust anchor separate from live certificates
def certificates():
    if (STATE / 'server.crt').exists():
        raise RuntimeError('existing native state requires an explicit reviewed rollout')
    subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-noenc',
                    '-sha256', '-days', '90', '-subj', '/CN=127.0.0.1',
                    '-addext', 'subjectAltName=IP:127.0.0.1',
                    '-addext', 'basicConstraints=critical,CA:FALSE',
                    '-addext', 'extendedKeyUsage=serverAuth',
                    '-keyout', str(STATE / 'server.key'), '-out', str(STATE / 'server.crt')],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    (STATE / 'server.key').chmod(0o600)


# do not advertise ingress until the exact scheduler is accepting mail
def wait_ready(port):
    context = ssl.create_default_context(cafile=str(STATE / 'server.crt'))
    for _ in range(180):
        try:
            request = urllib.request.Request(f'https://127.0.0.1:{port}/api/integrations/ticket-email', data=b'', method='POST', headers={'Host': 'dev.ferry.fyi', 'Content-Type': 'message/rfc822'})
            urllib.request.urlopen(request, context=context, timeout=2).close()
        except urllib.error.HTTPError as error:
            if error.code == 401:
                return
        except OSError:
            pass
        time.sleep(1)
    raise RuntimeError('native mail scheduler has not admitted ingress')


# verify physical custody without requiring new-message admission to be open
def wait_custody(port):
    context = ssl.create_default_context(cafile=str(STATE / 'server.crt'))
    # a paused receiver is healthy only when the local physical-owner probe agrees
    for _ in range(180):
        try:
            with urllib.request.urlopen(f'https://127.0.0.1:{port}/__ticket-email-custody', context=context, timeout=2) as response:
                # only the exact native owner response counts as custody readiness
                if response.status == 200 and response.read(16) == b'ready':
                    return
        except OSError:
            pass
        time.sleep(1)
    raise RuntimeError('native mail custody has not become active')


# verify the shared inbox targets this dev runtime before publishing customer copy
def verify_inbox():
    token = (Path.home() / '.config/ansel/cloudflare-audio-token').read_text().strip()
    base = 'https://api.cloudflare.com/client/v4'
    routes = '/zones/830039ad9097b6e7ded23b6bd54ad644/email/routing/rules'
    worker = '/accounts/520b594f1cd6f5aff63f5afcf5df1cb0/workers/scripts/ferry-fyi-ticket-email/settings'
    # read only routing metadata and never print provider credentials
    def read(path):
        request = urllib.request.Request(base + path, headers={'Authorization': 'Bearer ' + token})
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)['result']
    rules = read(routes)
    correct = any(rule.get('enabled') and rule.get('matchers') == [{'type': 'literal', 'field': 'to', 'value': 'tickets@ferry.fyi'}] and rule.get('actions') == [{'type': 'worker', 'value': ['ferry-fyi-ticket-email']}] for rule in rules)
    settings = read(worker)
    binding = next((value for value in settings.get('bindings', []) if value.get('name') == 'TICKET_EMAIL_INGRESS_URL'), {})
    if not correct or binding.get('text') != 'https://dev.ferry.fyi/api/integrations/ticket-email':
        raise RuntimeError('the shared inbox is not verified against dev')


# prevent forwarding to an old node container with writable executable storage
def compatibility_api_origin(image):
    server = inspect('ferryfyi-server-1')
    config = server['Config']
    host = server['HostConfig']
    if (not server['State']['Running'] or server['Image'] != image or
            config.get('User') != '1000:1000' or
            (config.get('Labels') or {}).get(NODE_BOUNDARY_LABEL) != '2' or
            not host['ReadonlyRootfs'] or 'ALL' not in (host.get('CapDrop') or []) or
            any(mount['Type'] != 'tmpfs' for mount in server['Mounts'])):
        raise RuntimeError('hardened development compatibility API is not running')
    ip = ipaddress.IPv4Address(server['NetworkSettings']['Networks']['ferryfyi_default']['IPAddress'])
    return f'http://{ip}:4040'


# replace only a previously hardened client while leaving mail custody running
def client(local, publish, image, api_origin):
    native = inspect('ferry-ticket-dev-native')
    port = json.loads((STATE / 'ports.json').read_text())['native']
    if not native['State']['Running']:
        raise RuntimeError('native custody is not running')
    wait_custody(port)
    if publish:
        wait_ready(port)
        verify_inbox()
    values = {key: local[key] for key in PUBLIC_KEYS if key in local}
    values.update({'NODE_ENV': 'development', 'BASE_URL': 'https://dev.ferry.fyi',
                   'TICKET_EMAIL_SETUP_ENABLED': '1' if publish else '0',
                   'TICKET_PDF_UPLOAD_ENABLED': '1', 'VITE_API_PROXY_TARGET': api_origin,
                   'VITE_WEATHER_ADVISORIES_PROXY_TARGET': f'https://127.0.0.1:{port}',
                   'VITE_WEATHER_ADVISORIES_PROXY_CA': '/ticket-dev/server.crt',
                   'VITE_TICKET_IMPORT_PROXY_TARGET': f'https://127.0.0.1:{port}',
                   'VITE_TICKET_IMPORT_PROXY_CA': '/ticket-dev/server.crt'})
    # refuse to remove quarantined or otherwise unrecognized containers
    old = inspect('ferry-ticket-dev-client', False)
    if old:
        labels = old['Config'].get('Labels') or {}
        if (labels.get('fyi.ferry.ticket-email-dev') != '1' or
                labels.get(NODE_BOUNDARY_LABEL) != '2' or
                not old['HostConfig']['ReadonlyRootfs'] or
                any(mount['Type'] != 'tmpfs' and not (
                    mount['Type'] == 'bind' and not mount['RW'] and
                    mount['Source'] == str(STATE / 'server.crt') and
                    mount['Destination'] == '/ticket-dev/server.crt'
                ) for mount in old['Mounts'])):
            raise RuntimeError('existing development client must remain preserved for recovery')
        subprocess.run(['docker', 'rm', '-f', old['Id']], check=True, stdout=subprocess.DEVNULL)
    # never restart the compatibility account writer while mail custody is installed
    write_env(STATE / 'client.env', values)
    start('ferry-ticket-dev-client', image,
          ['--network', 'host', '--env-file', str(STATE / 'client.env'),
           '--read-only', '--user', '1000:1000', '--cap-drop=ALL',
           '--security-opt=no-new-privileges', '--label', f'{NODE_BOUNDARY_LABEL}=2',
           '--tmpfs', '/tmp:rw,noexec,nosuid,nodev,size=256m',
           '-v', f'{STATE / "server.crt"}:/ticket-dev/server.crt:ro'],
          ['node', 'node_modules/vite/bin/vite.js', 'preview',
           '--config', 'client/vite.config.ts', '--port', '4040',
           '--strictPort', '--host', '127.0.0.1'])


# retain native parser and scheduler containers independently of the frontend shell
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path)
    parser.add_argument('--client-image', default=NODE_IMAGE,
                        help='hardened image with rebuilt public client artifacts')
    parser.add_argument('--native-port', type=int, default=4041)
    parser.add_argument('--publish-setup', action='store_true')
    args = parser.parse_args()
    # reject invalid binds before any startup or credential access
    if not 1 <= args.native_port <= 65535:
        parser.error('invalid native port')
    require_node_available()
    image = client_image()
    api_origin = compatibility_api_origin(image)
    # allow a frontend-only rollout without restarting the compatibility writer
    image = client_image(args.client_image)
    # keep the compatibility writer stopped while native custody is active
    old_app = inspect('ferryfyi-app-1', False)
    if old_app and old_app['State']['Running']:
        raise RuntimeError('stop the compatibility client before starting native mail')
    local = local_environment()
    STATE.mkdir(mode=0o700, parents=True, exist_ok=True)
    STATE.chmod(0o700)
    # verify current custody without implicitly replacing it
    if args.publish_setup:
        client(local, True, image, api_origin)
        print('verified dev email setup published at https://dev.ferry.fyi/tickets')
        return
    if not args.binary or not args.binary.is_file():
        parser.error('supply the freshly verified native --binary')
    if inspect('ferry-ticket-dev-native', False):
        raise RuntimeError('native custody already exists; do not replace retained mail owners implicitly')
    certificates()
    shutil.copyfile(args.binary, STATE / 'ferry-server')
    (STATE / 'ferry-server').chmod(0o700)
    addresses = []
    for name in ('ferry-ticket-dev-pdf', 'ferry-ticket-dev-upload-pdf'):
        # identical confined decoder images with separate finite service capacity
        start(name, 'ferry-ticket-pdf:local', ['--read-only', '--cap-drop=ALL',
              '--security-opt=no-new-privileges', '-p', '127.0.0.1::8080'])
        address = subprocess.check_output(['docker', 'port', name, '8080'], text=True).strip()
        if not address.startswith('127.0.0.1:'):
            raise RuntimeError('parser not bound to loopback')
        addresses.append(address)
    values = {key: local[key] for key in ('AUTH0_DOMAIN', 'AUTH0_CLIENT_AUDIENCE',
              'AUTH0_SERVER_ID', 'AUTH0_SERVER_SECRET', 'AUTH0_SERVER_AUDIENCE', 'WSDOT_API_KEY') if key in local}
    values.update(mail_secrets())
    values.update({'FERRY_LOCAL_DATABASE_URL': 'postgres://test:testing@127.0.0.1:5434/ferryfyi?sslmode=disable',
                   'FERRY_LOCAL_ENABLE_DEVELOPMENT_HOST': '1', 'FERRY_LOCAL_ENABLE_SCHEDULER': '1',
                   'FERRY_LOCAL_ENABLE_WSF_SEED': '1', 'FERRY_LOCAL_ENABLE_CAMERA_LINE_READ': '1',
                   'FERRY_LOCAL_ENABLE_TICKET_EMAIL': '1', 'FERRY_LOCAL_HTTPS_CERT': '/ticket-dev/server.crt',
                   'FERRY_LOCAL_HTTPS_KEY': '/ticket-dev/server.key', 'TICKET_EMAIL_RECEIVE_ENABLED': '1',
                   'TICKET_EMAIL_PROCESS_ENABLED': '1', 'TICKET_EMAIL_SCHEDULER_ACK': '1',
                   'TICKET_EMAIL_CLASSIFIER': '/app/ticket-email-runtime/classify',
                   'TICKET_EMAIL_PDF_URL': f'http://{addresses[0]}/decode-v1',
                   'TICKET_PDF_UPLOAD_ENABLED': '1', 'TICKET_PDF_UPLOAD_URL': f'http://{addresses[1]}/decode-v1'})
    write_env(STATE / 'native.env', values)
    (STATE / 'ports.json').write_text(json.dumps({'native': args.native_port}))
    start('ferry-ticket-dev-native', 'ferry-ticket-dev-web:local',
          ['--network', 'host', '--read-only', '--cap-drop=ALL', '--security-opt=no-new-privileges',
           '--user', f'{os.getuid()}:{os.getgid()}', '--env-file', str(STATE / 'native.env'),
           '-v', f'{STATE}:/ticket-dev:ro'], ['/ticket-dev/ferry-server', f'127.0.0.1:{args.native_port}'])
    client(local, False, image, api_origin)
    print('restartable native PDF and mail custody started; public email setup remains hidden pending verified routing')


# inspection of this module never reads credentials or starts services
if __name__ == '__main__':
    main()
