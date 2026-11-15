import copy
import unittest
from optimize_header_groups import effective_headers, header_sets, optimize, requests


class HeaderGroupingTests(unittest.TestCase):
    def fixture(self):
        groups = {'browser': {'User-Agent': 'Browser', 'Accept-Language': 'en'}}
        steps = []
        for i in range(12):
            groups[f'full-{i}'] = {'user-agent': 'Browser', 'accept-language': 'en', 'Referer': f'https://host/{i}', 'Accept': 'text/html'}
            steps.append({'request': {'name': str(i), 'useHeaders': ['browser', f'full-{i}'], 'headers': {'X-Unique': str(i)}, 'body': {'json': {'request': {'headers': {'untouched': 'yes'}}}}}})
        steps.append({'request': {'name': 'preflight', 'headers': {'Origin': 'https://other'}}})
        return {'version': 3, 'name': 'Fixture', 'profiles': {'local': {'default': True, 'headers': {'X-Default': 'default', 'ACCEPT': '*/*'}}, 'other': {'headers': {'X-Default': 'other'}}}, 'shared': {'headers': groups, 'transactions': {}}, 'flows': {'main': {'steps': steps}}}

    def test_factor_and_preserve_overrides_and_absence(self):
        plan = self.fixture()
        snapshot = copy.deepcopy(plan)
        result = optimize(plan)
        self.assertEqual(len(header_sets(result)), 1)
        self.assertEqual(plan, snapshot)
        # Format v3: sets live under `shared.headers`, which stays before `flows`; the
        # default profile's headers count as what every request starts from.
        self.assertEqual(list(result), ['version', 'name', 'profiles', 'shared', 'flows'])
        self.assertEqual(result['shared']['transactions'], {})
        self.assertEqual(effective_headers(plan, {})['x-default'], 'default')
        for old, new in zip(requests(plan), requests(result)):
            self.assertEqual(effective_headers(plan, old), effective_headers(result, new))
            self.assertEqual(old.get('body'), new.get('body'))
        self.assertNotIn('useHeaders', list(requests(result))[-1])
        self.assertEqual(optimize(result), result)

    def test_nested_steps_and_disabled_backup_dont_inflate_groups(self):
        plan = self.fixture()
        original = copy.deepcopy(plan['flows']['main']['steps'])
        branch = original
        for kind in ('transaction', 'parallel', 'repeat', 'while', 'forEach'):
            branch = [{kind: {'steps': branch}}]
        plan['flows']['main']['steps'] = [{'if': {'then': branch, 'else': copy.deepcopy(branch)}}]
        plan['flows']['backup'] = copy.deepcopy(plan['flows']['main'])
        result = optimize(plan)
        self.assertEqual(len(list(requests(result))), 52)
        self.assertEqual(len(header_sets(result)), 1)
        for old, new in zip(requests(plan), requests(result)):
            self.assertEqual(effective_headers(plan, old), effective_headers(result, new))

    def test_unresolved_references_fail_without_mutation(self):
        plan = self.fixture()
        plan['flows']['main']['steps'].append({'include': 'other.yaml'})
        with self.assertRaisesRegex(ValueError, 'included'):
            optimize(plan)
        plan['flows']['main']['steps'] = [{'request': {'useHeaders': ['missing']}}]
        with self.assertRaises(KeyError):
            optimize(plan)

    def test_nothing_to_share_leaves_no_empty_shared(self):
        plan = {'version': 3, 'name': 'One', 'flows': {'main': {'steps': [{'request': {'url': 'https://h/a', 'headers': {'A': '1', 'B': '2'}}}]}}}
        self.assertNotIn('shared', optimize(plan))
        plan['shared'] = {'headers': {}, 'transactions': {'t': {'steps': []}}}
        self.assertEqual(optimize(plan)['shared'], {'transactions': {'t': {'steps': []}}})

    def test_a_plan_without_shared_gets_it_before_flows(self):
        plan = self.fixture()
        groups = plan.pop('shared')['headers']
        for request in requests(plan):
            merged = {}
            for name in request.pop('useHeaders', []):
                merged.update({k.lower(): v for k, v in groups[name].items()})
            merged.update(request.get('headers', {}))
            request['headers'] = merged
        result = optimize(plan)
        self.assertEqual(list(result), ['version', 'name', 'profiles', 'shared', 'flows'])
        self.assertEqual(len(header_sets(result)), 1)


if __name__ == '__main__':
    unittest.main()
