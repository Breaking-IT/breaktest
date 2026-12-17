import MarkdownIt from 'markdown-it';
import {renderChatVisual} from './chat-visual.ts';
import {evidenceTarget} from './chat-ux.ts';

// Model output is untrusted. HTML remains text, images never fetch remote content,
// and only explicit web/mail links are rendered as links.
const markdown = new MarkdownIt({html:false, linkify:true, breaks:true});
markdown.validateLink = url => /^(https?:|mailto:)/i.test(url) || !!evidenceTarget(url);
markdown.renderer.rules.image = (tokens,index) =>
  markdown.utils.escapeHtml(tokens[index].content);

// Convert references to buttons, never dispatch custom schemes to the webview.
// Also recognize common project paths in inline code outside existing links.
markdown.core.ruler.after('inline', 'studio_references', state => {
  for (const block of state.tokens) {
    let link = false, studio = false;
    for (const token of block.children ?? []) {
      if (token.type === 'link_open') {
        link = true;
        const ref = String(token.attrGet('href') ?? '');
        studio = !!evidenceTarget(ref);
        if (studio) {
          token.type = 'studio_open';
          token.tag = 'button';
          token.attrs = [['type','button'], ['data-evidence',ref], ['title','Open in Studio · '+ref.slice(7)]];
        }
      } else if (token.type === 'link_close') {
        if (studio) { token.type = 'studio_close'; token.tag = 'button'; }
        link = studio = false;
      } else if (!link && token.type === 'code_inline' && /^(?:\.\/)?(?:breaktest\.config|(?:flows|tests|profiles|shared)\/[\w./-]+)\.ts(?::\d+)?$/.test(token.content)) {
        const ref = 'studio:file/'+token.content;
        if (evidenceTarget(ref)) token.meta = {ref};
      }
    }
  }
});
const inline = markdown.renderer.rules.code_inline!;
markdown.renderer.rules.code_inline = (tokens,index,options,env,self) => {
  const code = inline(tokens,index,options,env,self);
  const ref = tokens[index].meta?.ref;
  return typeof ref === 'string' ? `<button type="button" data-evidence="${markdown.utils.escapeHtml(ref)}" title="Open in Studio">${code}</button>` : code;
};
const copyBlock = (kind:'code'|'table') => `<div class="chat-block"><button type="button" data-copy="${kind}">Copy ${kind}</button>`;
for (const rule of ['fence','code_block'] as const) {
  const original = markdown.renderer.rules[rule]!;
  markdown.renderer.rules[rule] = (tokens,index,options,env,self) => {
    const token = tokens[index];
    const visual = rule === 'fence' ? renderChatVisual(token.info.trim(), token.content, markdown.utils.escapeHtml) : null;
    return visual ?? copyBlock('code') + original(tokens,index,options,env,self) + '</div>\n';
  };
}
markdown.renderer.rules.table_open = () => copyBlock('table') + '<table>\n';
markdown.renderer.rules.table_close = () => '</table></div>\n';
const defaultLink = markdown.renderer.rules.link_open;
markdown.renderer.rules.link_open = (tokens,index,options,env,self) => {
  tokens[index].attrSet('target','_blank');
  tokens[index].attrSet('rel','noopener noreferrer');
  return defaultLink ? defaultLink(tokens,index,options,env,self) : self.renderToken(tokens,index,options);
};
export function renderChatMarkdown(text:string):string { return markdown.render(text); }
