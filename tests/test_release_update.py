import unittest
from unittest.mock import Mock, call, patch

import requests

from scripts import release_update


class ReleaseUpdateProxyTests(unittest.TestCase):
    def test_github_api_falls_back_to_proxies_in_configured_order(self):
        response = Mock()
        response.raise_for_status.return_value = None
        with patch.object(requests, 'get', side_effect=[
            requests.ConnectionError('github unavailable'),
            requests.ConnectionError('first proxy unavailable'),
            response,
        ]) as get:
            result = release_update.get_github('https://api.github.com/releases/latest', timeout=(1, 2))

        self.assertIs(result, response)
        self.assertEqual(get.call_args_list, [
            call('https://api.github.com/releases/latest', timeout=(1, 2)),
            call('https://gh-proxy.com/https://api.github.com/releases/latest', timeout=(1, 2)),
            call('https://gh-proxy.org/https://api.github.com/releases/latest', timeout=(1, 2)),
        ])

    def test_github_api_reports_all_failed_sources(self):
        with patch.object(requests, 'get', side_effect=requests.ConnectionError('offline')):
            with self.assertRaises(requests.RequestException) as raised:
                release_update.get_github('https://api.github.com/releases/latest', timeout=(1, 2))

        message = str(raised.exception)
        for host in ('api.github.com', 'gh-proxy.com', 'gh-proxy.org', 'ghfast.top'):
            self.assertIn(host, message)


if __name__ == '__main__':
    unittest.main()
