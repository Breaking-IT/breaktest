import {test} from 'node:test';
import assert from 'node:assert/strict';
import {conflictQuestion, diskChanges, isStaleSave, newConflicts, combine, saveChecked, syncPoint, type SaveDecision} from '../src/lib/disk-sync.ts';

const reader=(disk:Record<string,string>)=>async(file:string)=>{if(!(file in disk))throw new Error('missing');return disk[file];};

test('after the agent edited files: clean buffers reload, unsaved ones conflict, nothing else moves',async()=>{
  const changes=await diskChanges({
    '/p/breaktest.config.ts':{text:'config',saved:'config'},            // unchanged on disk
    '/p/flows/a.ts':{text:'old a',saved:'old a'},                         // agent edited, no typing
    '/p/flows/b.ts':{text:'typed b',saved:'old b'},                       // agent edited, user typed
    '/p/flows/c.ts':{text:'same',saved:'old c'},                          // user typed what the agent wrote
    '/p/flows/gone.ts':{text:'kept',saved:'kept'},                        // deleted on disk
  },reader({'/p/breaktest.config.ts':'config','/p/flows/a.ts':'agent a','/p/flows/b.ts':'agent b','/p/flows/c.ts':'same'}));
  assert.deepEqual(changes.reload,{'/p/flows/a.ts':'agent a'});
  assert.deepEqual(changes.conflicts,{'/p/flows/b.ts':'agent b'});
  assert.deepEqual(changes.settled,{'/p/flows/c.ts':'same'});
});

test('a conflict is asked about once per text on disk',()=>{
  const asked=new Map<string,string>();
  assert.deepEqual(newConflicts({'/p/b.ts':'v1','/p/a.ts':'v1'},asked),['/p/a.ts','/p/b.ts']);
  asked.set('/p/a.ts','v1');asked.set('/p/b.ts','v1');
  assert.deepEqual(newConflicts({'/p/b.ts':'v1'},asked),[]);
  // The agent changed it again: ask again.
  assert.deepEqual(newConflicts({'/p/b.ts':'v2'},asked),['/p/b.ts']);
  const question=conflictQuestion('flows/b.ts');
  assert.equal(question.title,'Load the version of flows/b.ts on disk?');
  assert.match(question.message!,/flows\/b\.ts was changed on disk.*unsaved edits/s);
  assert.match(question.message!,/Undo/);
  assert.deepEqual([question.confirm,question.cancel],['Load from disk','Keep my edits']);
});

test('a clean editor reloads the agent file and identical unsaved edits settle without a prompt or write', async () => {
  const io = {
    read: async () => 'agent',
    save: async (_: string, text: string, expected: string) => {
      assert.notEqual(text, 'old');
      assert.equal(expected, 'old');
      throw new Error('changed on disk');
    },
    resolve: async () => assert.fail('no conflict'),
  };
  for (const text of ['old', 'agent']) {
    assert.equal(await saveChecked('a', 'a', { saved: 'old', text }, io), 'agent');
  }
});

test('both versions survive cancel, and the next save can adopt disk, replace or combine', async () => {
  const buffer = { saved: 'old', text: 'mine' };
  let disk = 'agent', choice: SaveDecision = null, writes = 0;
  const save = () => saveChecked('a', 'a', buffer, {
    read: async () => disk,
    save: async (_, text, expected) => {
      if (disk !== expected) throw new Error('changed on disk');
      disk = text;
      writes++;
    },
    resolve: async conflict => {
      assert.deepEqual(conflict, { ...buffer, name: 'a', disk });
      return choice;
    },
  });
  assert.equal(await save(), null);
  assert.equal(disk, 'agent');
  choice = 'disk';
  assert.equal(await save(), 'agent');
  assert.equal(writes, 0);
  choice = { combined: 'both' };
  assert.equal(await save(), 'both');
  assert.equal(disk, 'both');
  choice = 'editor';
  assert.equal(await save(), 'mine');
  assert.equal(disk, 'mine');
});

test('a second disk change during review is never overwritten or silently accepted', async () => {
  for (const choice of ['disk', 'editor'] as const) {
    let disk = 'agent';
    await assert.rejects(saveChecked('a', 'a', { saved: 'base', text: 'mine' }, {
      read: async () => disk,
      save: async (_, text, expected) => {
        if (disk !== expected) throw new Error('changed on disk');
        disk = text;
      },
      resolve: async () => { disk = 'newer'; return choice; },
    }), /changed/);
    assert.equal(disk, 'newer');
  }
  assert.ok(isStaleSave('Error: file changed on disk; reload before saving'));
  assert.ok(!isStaleSave('cannot save: permission denied'));
});

test('the proposed combination retains independent edits and refuses overlaps', () => {
  const saved = 'one\ntwo\nthree\n';
  assert.equal(combine({ saved, text: 'ONE\ntwo\nthree\n' }, 'one\ntwo\nTHREE\n'), 'ONE\ntwo\nTHREE\n');
  assert.equal(combine({ saved, text: 'zero\none\ntwo\nthree\n' }, 'one\nthree\n'), 'zero\none\nthree\n');
  assert.equal(combine({ saved, text: 'A\ntwo\nthree\n' }, 'B\ntwo\nthree\n'), null);
  assert.equal(combine({ saved, text: 'A\n' + saved }, 'B\n' + saved), null);
  assert.equal(combine({ saved, text: 'A\n' + saved }, 'A\n' + saved + 'end'), 'A\n' + saved + 'end');
});

test('files are read again when a tool call finishes and when the turn ends',()=>{
  const running=syncPoint({id:'t',activity:[{status:'running'}]},true);
  assert.equal(syncPoint({id:'t',activity:[{status:'running'}]},true),running);
  const done=syncPoint({id:'t',activity:[{status:'completed'}]},true);
  assert.notEqual(done,running);
  assert.notEqual(syncPoint({id:'t',activity:[{status:'completed'}]},false),done);
  assert.equal(syncPoint(undefined,false),':0:false');
});
