import MarkdownIt from 'markdown-it';

// Model output is untrusted. HTML remains text, images never fetch remote content,
// and only explicit web/mail links are rendered as links.
const markdown = new MarkdownIt({html:false, linkify:true, breaks:true});
markdown.validateLink = url => /^(https?:|mailto:)/i.test(url);
markdown.renderer.rules.image = (tokens,index) =>
  markdown.utils.escapeHtml(tokens[index].content);
const defaultLink = markdown.renderer.rules.link_open;
markdown.renderer.rules.link_open = (tokens,index,options,env,self) => {
  tokens[index].attrSet('target','_blank');
  tokens[index].attrSet('rel','noopener noreferrer');
  return defaultLink ? defaultLink(tokens,index,options,env,self) : self.renderToken(tokens,index,options);
};
export function renderChatMarkdown(text:string):string { return markdown.render(text); }
