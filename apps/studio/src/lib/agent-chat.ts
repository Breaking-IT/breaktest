/** A tool call of a turn; `step` orders it among the turn's messages (absent in older chats). */
export type ChatActivity = {id:string; label:string; status:string; step?:number};
/** One text block of the reply as the agent wrote it, numbered like the tool calls. */
export type ChatPart = {step:number; text:string};
/** A message the user sent into the running turn; `step` once the agent read it. */
export type ChatFollowUp = {text:string; step?:number};
export type ChatTurn = {id:string; screenshot?:boolean; files?:string[]; undone?:boolean; editError?:string; model?:string; effort?:string; prompt:string; text:string; parts?:ChatPart[]; followUps?:ChatFollowUp[]; startedAt?:number; endedAt?:number; status:'running'|'completed'|'failed'|'stopped'; error:string|null; activity:ChatActivity[]};
export type ChatState = {path:string; undoable?:string[]; agent:string; session:string|null; running:boolean; storageError?:string|null; turns:ChatTurn[]};
export function emptyChat(path:string,agent:string):ChatState{return {path,agent,session:null,running:false,turns:[]};}
