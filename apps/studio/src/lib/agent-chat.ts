export type ChatTurn = {id:string; screenshot?:boolean; files?:string[]; undone?:boolean; editError?:string; model?:string; effort?:string; prompt:string; text:string; status:'running'|'completed'|'failed'|'stopped'; error:string|null; activity:{id:string;label:string;status:string}[]};
export type ChatState = {path:string; undoable?:string[]; agent:string; session:string|null; running:boolean; storageError?:string|null; turns:ChatTurn[]};
export function emptyChat(path:string,agent:string):ChatState{return {path,agent,session:null,running:false,turns:[]};}
