import { useState } from 'react';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { PrismLight as SyntaxHighlighter } from 'react-syntax-highlighter';
import { vscDarkPlus } from 'react-syntax-highlighter/dist/esm/styles/prism';
import bash from 'react-syntax-highlighter/dist/esm/languages/prism/bash';
import c from 'react-syntax-highlighter/dist/esm/languages/prism/c';
import cpp from 'react-syntax-highlighter/dist/esm/languages/prism/cpp';
import diff from 'react-syntax-highlighter/dist/esm/languages/prism/diff';
import http from 'react-syntax-highlighter/dist/esm/languages/prism/http';
import ini from 'react-syntax-highlighter/dist/esm/languages/prism/ini';
import javascript from 'react-syntax-highlighter/dist/esm/languages/prism/javascript';
import json from 'react-syntax-highlighter/dist/esm/languages/prism/json';
import markdown from 'react-syntax-highlighter/dist/esm/languages/prism/markdown';
import markup from 'react-syntax-highlighter/dist/esm/languages/prism/markup';
import powershell from 'react-syntax-highlighter/dist/esm/languages/prism/powershell';
import python from 'react-syntax-highlighter/dist/esm/languages/prism/python';
import rust from 'react-syntax-highlighter/dist/esm/languages/prism/rust';
import sql from 'react-syntax-highlighter/dist/esm/languages/prism/sql';
import typescript from 'react-syntax-highlighter/dist/esm/languages/prism/typescript';
import yaml from 'react-syntax-highlighter/dist/esm/languages/prism/yaml';

// Регистрируем только востребованные для SecOps/разработки языки,
// чтобы уменьшить размер JS-бандла в несколько раз.
SyntaxHighlighter.registerLanguage('bash', bash);
SyntaxHighlighter.registerLanguage('c', c);
SyntaxHighlighter.registerLanguage('cpp', cpp);
SyntaxHighlighter.registerLanguage('diff', diff);
SyntaxHighlighter.registerLanguage('http', http);
SyntaxHighlighter.registerLanguage('ini', ini);
SyntaxHighlighter.registerLanguage('javascript', javascript);
SyntaxHighlighter.registerLanguage('json', json);
SyntaxHighlighter.registerLanguage('markdown', markdown);
SyntaxHighlighter.registerLanguage('markup', markup);
SyntaxHighlighter.registerLanguage('powershell', powershell);
SyntaxHighlighter.registerLanguage('python', python);
SyntaxHighlighter.registerLanguage('rust', rust);
SyntaxHighlighter.registerLanguage('sql', sql);
SyntaxHighlighter.registerLanguage('typescript', typescript);
SyntaxHighlighter.registerLanguage('yaml', yaml);

SyntaxHighlighter.alias('bash', ['sh', 'shell', 'zsh']);
SyntaxHighlighter.alias('powershell', ['ps1', 'pwsh']);
SyntaxHighlighter.alias('python', ['py']);
SyntaxHighlighter.alias('javascript', ['js']);
SyntaxHighlighter.alias('typescript', ['ts']);
SyntaxHighlighter.alias('rust', ['rs']);
SyntaxHighlighter.alias('yaml', ['yml']);
SyntaxHighlighter.alias('markup', ['html', 'xml']);
SyntaxHighlighter.alias('markdown', ['md']);

type CodeBlockProps = {
  language?: string;
  code: string;
};

/** Блок кода с подсветкой синтаксиса и кнопкой копирования в буфер обмена. */
function CodeBlock({ language, code }: CodeBlockProps) {
  const [copied, setCopied] = useState(false);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Буфер обмена может быть недоступен в ограниченном контексте WebView.
    }
  }

  return (
    <div className="code-block">
      <div className="code-header">
        <span>{language || 'код'}</span>
        <button type="button" onClick={() => void handleCopy()}>
          {copied ? 'Скопировано' : 'Копировать'}
        </button>
      </div>
      <SyntaxHighlighter
        language={language || 'text'}
        style={vscDarkPlus}
        customStyle={{ margin: 0, background: '#202020', fontSize: '13px' }}
      >
        {code}
      </SyntaxHighlighter>
    </div>
  );
}

/**
 * Рендерит Markdown-сообщения модели и пользователя (таблицы GFM, блоки кода).
 * Ссылки из ответов модели намеренно сделаны некликабельными для защиты от фишинга.
 */
export function RichText({ text }: { text: string }) {
  return (
    <Markdown
      remarkPlugins={[remarkGfm]}
      components={{
        pre: ({ children }) => <>{children}</>,
        code: ({ className, children, ...props }) => {
          const raw = String(children);
          const code = raw.replace(/\n$/, '');
          const language = /language-([\w-]+)/.exec(className || '')?.[1];
          const isBlock = Boolean(language) || raw.includes('\n');

          if (isBlock) {
            return <CodeBlock language={language} code={code} />;
          }

          return (
            <code className="inline-code" {...props}>
              {children}
            </code>
          );
        },
        a: ({ href, children }) => (
          <span className="disabled-link" title={href}>
            {children}
          </span>
        ),
      }}
    >
      {text}
    </Markdown>
  );
}
