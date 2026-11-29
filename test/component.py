import os
import unittest

from util.Docker import Docker


class RustService(unittest.TestCase):
    def test_cargo(self):
        script_dir = os.path.dirname(os.path.realpath(__file__))
        code_dir = script_dir + "/.."
        command = ['docker', 'run', '--rm', '-v', code_dir + ':/usr/src/carts', '-w', '/usr/src/carts',
                   'rust:1-alpine', 'sh', '-c', 'apk add --no-cache musl-dev >/dev/null && ' + ' '.join(['cargo', 'test', '--test', 'mongo'])]
        print(Docker().execute(command))


if __name__ == '__main__':
    unittest.main()
