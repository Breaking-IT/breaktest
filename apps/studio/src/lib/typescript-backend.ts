import type { Backend, Checked, OutlineNode, Transport } from "./backend.ts";
import { isTypeScript, projectVariables, resolveSleeps, typescriptOutline, type TypeScriptNode } from "./typescript-plan.ts";
import ts from "typescript";

function resolve(from: string, relative: string): string {
  const parts = `${from.slice(0, from.lastIndexOf('/') + 1)}${relative}`.split('/');
  const out: string[]=[];
  for (const part of parts) { if(part==='..') out.pop(); else if(part!=='.') out.push(part); }
  return out.join('/');
}
/** A warning for each request whose literal `id` (or old `rec`) an earlier request call site already has; it
 *  names both places. A call in a loop or a shared function is one site, so the unexpanded outline is read. */
export function duplicateIds(outline: OutlineNode[], entry: string, root: string): Checked["diagnostics"] {
  const first = new Map<string, string>(), out: Checked["diagnostics"] = [];
  const place = (n: OutlineNode) => n.file ? (n.file.startsWith("/") ? n.file : `${root}/${n.file}`) : entry;
  const visit = (nodes: OutlineNode[]) => {
    for (const n of nodes) {
      const id = (n as TypeScriptNode).rec;
      if (n.kind === "request" && id) {
        const at = `${n.file || entry.split("/").at(-1)}:${n.line}`, earlier = first.get(id);
        if (earlier) out.push({ severity: "warning", code: "duplicate-id", message: `Request id \`${id}\` is also used at ${earlier}; an id names one request.`, file: place(n), line: n.line, column: 1, path: "" });
        else first.set(id, at);
      }
      visit(n.children);
    }
  };
  visit(outline);
  return out;
}
/** What Studio says about a plan in the YAML format, which it no longer opens. */
export const YAML_UNSUPPORTED = "YAML plans are no longer supported; open a TypeScript project (breaktest.config.ts)";
const isYaml = (path: string) => /\.ya?ml$/i.test(path);
/** The file a path opens: a `.ts` (or `.js`) file as it is, a folder by its `breaktest.config.ts`.
 *  A YAML plan, or a folder that only has a `breaktest.yaml`, is refused with `YAML_UNSUPPORTED`. */
export async function projectFile(api: Pick<Transport, "readFile" | "listFiles">, path: string): Promise<string> {
  if (isYaml(path)) throw new Error(YAML_UNSUPPORTED);
  if (isTypeScript(path)) return path;
  const folder = path.replace(/[\\/]+$/, "");
  const config = `${folder}/breaktest.config.ts`;
  try { await api.readFile(config); return config; } catch { /* not there: say why below */ }
  let names: string[] = [];
  try { names = (await api.listFiles(folder)).filter((entry) => !entry.dir).map((entry) => entry.name); } catch { /* no folder */ }
  if (names.some(isYaml) && names.some((name) => /^breaktest\.ya?ml$/i.test(name))) throw new Error(YAML_UNSUPPORTED);
  throw new Error(`${path} is not a TypeScript project: open a folder with a breaktest.config.ts, or a .ts file`);
}
/** Opens and checks TypeScript projects on top of a transport. The outline is static; it never
 *  executes a config merely to render Studio. */
export function withTypeScript(api: Transport): Backend {
  async function check(path: string, buffers: Record<string,string>): Promise<Checked> {
    if (!isTypeScript(path)) throw new Error(isYaml(path) ? YAML_UNSUPPORTED : `${path} is not a TypeScript file`);
    const seen=new Set<string>(), outline:OutlineNode[]=[], diagnostics:Checked['diagnostics']=[], tests:Checked['tests']=[];
    const rootDir=path.slice(0,path.lastIndexOf('/'));
    const variables:Record<string,string>={};
    const imports=new Map<string,Map<string,{file:string;exportName:string}>>();
    async function read(file:string, required=true):Promise<void> {
      if(seen.has(file))return; seen.add(file);
      let text:string;
      try { text=buffers[file] ?? await api.readFile(file); } catch(error) { if(required)diagnostics.push({severity:'error',code:'ts-import',message:String(error),file,line:1,column:1,path:''}); return; }
      const checked=typescriptOutline(text,file); Object.assign(variables,projectVariables(text,file));
      const relative=file===path?'':file.startsWith(rootDir+'/')?file.slice(rootDir.length+1):file;
      const stamp=(nodes:OutlineNode[]):OutlineNode[]=>nodes.map(n=>({...n,file:relative,detail:n.kind==='flow'?`${relative||file.split('/').at(-1)}#${n.detail}`:n.detail,children:stamp(n.children)}));
      outline.push(...stamp(checked.outline)); diagnostics.push(...checked.diagnostics); tests.push(...checked.tests);
      const parsed=ts.createSourceFile(file,text,ts.ScriptTarget.Latest,true,ts.ScriptKind.TS);
      for(const node of parsed.statements) if(ts.isImportDeclaration(node)&&ts.isStringLiteral(node.moduleSpecifier)&&node.moduleSpecifier.text.startsWith('.')) {
        const base=resolve(file,node.moduleSpecifier.text);
        let found=false;
        for(const candidate of /\.[cm]?[jt]s$/.test(base)?[base]:[base+'.ts',base+'.js',base+'/index.ts']) {
          try { if(!(candidate in buffers)) buffers[candidate]=await api.readFile(candidate); await read(candidate);
            const localMap=imports.get(relative)??new Map<string,{file:string;exportName:string}>();
            const dependency=candidate===path?'':candidate.startsWith(rootDir+'/')?candidate.slice(rootDir.length+1):candidate;
            const bindings=node.importClause?.namedBindings;
            if(bindings&&ts.isNamedImports(bindings))for(const item of bindings.elements)localMap.set(item.name.text,{file:dependency,exportName:item.propertyName?.text??item.name.text});
            imports.set(relative,localMap); found=true; break; }catch{}
        }
        if(!found)diagnostics.push({severity:'error',code:'ts-import',message:`Cannot resolve ${node.moduleSpecifier.text}`,file,line:parsed.getLineAndCharacterOfPosition(node.getStart(parsed)).line+1,column:1,path:''});
      }
    }
    await read(path);
    resolveSleeps(outline,variables);
    diagnostics.push(...duplicateIds(outline, path, rootDir));
    const fragments=outline.filter(n=>n.kind==='fragment');
    const expand=(nodes:OutlineNode[],ancestors:Set<string>):OutlineNode[]=>nodes.map(node=>{
      const identity=`${node.file}:${node.detail}`;
      if(node.kind==='call'&&!ancestors.has(identity)){
        const imported=imports.get(node.file??'')?.get(node.detail);
        const target=fragments.find(n=>(n.file??'')===(imported?.file??node.file??'')&&n.label===(imported?.exportName??node.detail));
        if(target){
          const qualify=(nodes:OutlineNode[]):OutlineNode[]=>nodes.map(n=>({...n,path:[...n.path,'@caller',node.file??'',...node.path],children:qualify(n.children)}));
          return {...node,children:qualify(expand(target.children,new Set([...ancestors,identity])))};
        }
      }
      return {...node,children:expand(node.children,ancestors)};
    });
    return {name:path.split('/').at(-1)??null,diagnostics,outline:expand(outline,new Set()),tests,root:rootDir};
  }
  async function open(target: string) {
    const path = await projectFile(api, target);
    const text = await api.readFile(path);
    return { path, text, checked: await check(path, { [path]: text }) };
  }
  return { ...api, check, open };
}
