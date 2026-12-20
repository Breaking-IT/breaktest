import test from 'node:test';
import assert from 'node:assert/strict';
import {starterLeftovers, STARTER_FLOW_FILE} from '../src/lib/starter-leftovers.ts';
import {newTypeScriptProject, starterFlow} from '../src/lib/new-project.ts';
import {typescriptOutline} from '../src/lib/typescript-plan.ts';

const outline = (sources: Record<string, string>) => Object.entries(sources).flatMap(([file, text]) =>
  typescriptOutline(text, file).outline.map((n) => (file ? {...n, file} : n)));
const found = (sources: Record<string, string>) => starterLeftovers(sources, outline(sources)).map((n) => `${n.kind} ${n.label}`);

test('the starter flow and profile are found while unchanged', () => {
  const config = newTypeScriptProject('Shop');
  assert.deepEqual(found({'': config, [STARTER_FLOW_FILE]: starterFlow}), ['flow Main', 'profile local']);
  // A recording import takes the address out of the profile: still the starter's.
  const addressless = config.replace(/\n {12}http: \{\n {16}baseUrl: "http:\/\/localhost",\n {12}\},/, '');
  assert.notEqual(addressless, config);
  assert.deepEqual(found({'': addressless}), ['profile local']);
});

test('a changed flow or profile is the user\'s and stays', () => {
  const config = newTypeScriptProject('Shop');
  const flow = starterFlow.replace('vu.get("/")', 'vu.get("/home")');
  const profile = config.replace('"http://localhost"', '"https://shop.test"');
  assert.deepEqual(found({'': profile, [STARTER_FLOW_FILE]: flow}), []);
});

test('removing the starter example leaves no blank lines behind', async () => {
  const {deleteEntity, planFlowDeletion} = await import('../src/lib/project-entities.ts');
  const sources: Record<string, string> = {'': newTypeScriptProject('Shop'), [STARTER_FLOW_FILE]: starterFlow};
  const [flow, profile] = starterLeftovers(sources, outline(sources));
  // As Studio removes them: the later in the source first.
  const after = {...sources};
  for (const p of deleteEntity(after, profile)) after[p.file] = p.after!;
  for (const p of planFlowDeletion(after, flow).patches) { if (p.after === null) delete after[p.file]; else after[p.file] = p.after; }
  assert.equal(after[STARTER_FLOW_FILE], undefined);
  assert.doesNotMatch(after[''], /\n[ \t]*\n[ \t]*[}\]]/, after['']);
  assert.match(after[''], /profiles: \{\n {4}\},\n {4}tests: \{\n {4}\},/, after['']);
});

test("removing the starter commits the manifest before deleting main and keeps the imported test", async () => {
  const {planFlowDeletion, prepareModuleRemoval} = await import('../src/lib/project-entities.ts');
  const config = newTypeScriptProject("Shop")
    .replace("export default", 'import { shop } from "./flows/shop";\nexport default')
    .replace("tests: {", "tests: { checkout: { flows: [{ flow: shop }] },");
  const sources = {"": config, [STARTER_FLOW_FILE]: starterFlow};
  const [flow] = starterLeftovers(sources, outline(sources));
  const {patches} = planFlowDeletion(sources, flow);
  const [manifest, deletion] = prepareModuleRemoval([...patches].reverse(), config);
  assert.equal(manifest.file, "");
  assert.equal(manifest.persist, true);
  assert.doesNotMatch(manifest.after!, /flows\/main|smoke:/);
  assert.match(manifest.after!, /checkout:/);
  assert.equal(deletion.file, STARTER_FLOW_FILE);
  assert.equal(deletion.after, null);
  assert.ok(prepareModuleRemoval(patches, "previous revision").every(p => !p.persist));
});
