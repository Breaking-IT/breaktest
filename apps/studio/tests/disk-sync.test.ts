import {test} from 'node:test';
import assert from 'node:assert/strict';
import {conflictQuestion, diskChanges, isStaleSave, newConflicts, saveChecked, staleSaveQuestion, syncPoint} from '../src/lib/disk-sync.ts';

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

test('a save over a file the agent changed asks, and only replaces it on yes',async()=>{
  let disk='agent', base='mine before';
  const questions:unknown[]=[];
  const io=(answer:boolean)=>({
    save:async(_:string,text:string)=>{if(disk!==base)throw new Error('/p/a.ts: file changed on disk; reload before saving');disk=base=text;},
    read:async()=>{base=disk;return disk;},
    confirm:async(q:unknown)=>{questions.push(q);return answer;},
  });
  assert.equal(await saveChecked('/p/a.ts','flows/a.ts','mine',io(false)),false);
  assert.equal(disk,'agent');
  assert.equal(await saveChecked('/p/a.ts','flows/a.ts','mine',io(true)),true);
  assert.equal(disk,'mine');
  assert.equal(questions.length,2);
  assert.deepEqual(questions[0],staleSaveQuestion('flows/a.ts'));
  // A save that is not stale asks nothing; other errors are not swallowed.
  assert.equal(await saveChecked('/p/a.ts','flows/a.ts','again',io(false)),true);
  assert.equal(questions.length,2);
  await assert.rejects(saveChecked('/p/a.ts','a',' x',{...io(true),save:async()=>{throw new Error('disk full');}}),/disk full/);
  assert.ok(isStaleSave('Error: file changed on disk; reload before saving'));
  assert.ok(!isStaleSave('cannot save: permission denied'));
});

test('files are read again when a tool call finishes and when the turn ends',()=>{
  const running=syncPoint({id:'t',activity:[{status:'running'}]},true);
  assert.equal(syncPoint({id:'t',activity:[{status:'running'}]},true),running);
  const done=syncPoint({id:'t',activity:[{status:'completed'}]},true);
  assert.notEqual(done,running);
  assert.notEqual(syncPoint({id:'t',activity:[{status:'completed'}]},false),done);
  assert.equal(syncPoint(undefined,false),':0:false');
});
