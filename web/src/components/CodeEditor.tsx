import { useRef } from 'react';
import { closeCompletion } from '@codemirror/autocomplete';
import CodeMirror, { EditorView } from '@uiw/react-codemirror';
import { PostgreSQL, sql } from '@codemirror/lang-sql';
import { cx } from '../lib/format';

export interface CodeEditorProps {
  value: string;
  onChange?: (value: string) => void;
  /** Table names per schema, used for keyword and table completion. */
  schema?: Record<string, string[]>;
  height?: string;
  readOnly?: boolean;
  placeholder?: string;
  ariaLabel?: string;
  /** Called on Mod-Enter (Cmd+Enter on macOS, Ctrl+Enter elsewhere). */
  onRun?: () => void;
  wrap?: boolean;
  onSelection?: (text: string) => void;
  className?: string;
  autoFocus?: boolean;
}

/**
 * SQL editor surface. CodeMirror 6 with the PostgreSQL dialect, styled by
 * `.pogdb-editor` in styles.css so it inherits the Studio tokens.
 */
export function CodeEditor({
  value,
  onChange,
  schema,
  height = '300px',
  readOnly = false,
  placeholder,
  ariaLabel = 'SQL editor',
  onRun,
  wrap,
  onSelection,
  className,
  autoFocus = false,
}: CodeEditorProps) {
  const view = useRef<EditorView | null>(null);
  return (
    <div
      className={cx(
        'pogdb-editor overflow-hidden rounded-panel border border-line bg-surface',
        className,
      )}
      onKeyDownCapture={(event) => {
        if (onRun && (event.metaKey || event.ctrlKey) && event.key === 'Enter') {
          event.preventDefault();
          event.stopPropagation();
          if (view.current) closeCompletion(view.current);
          onRun();
        }
      }}
    >
      <CodeMirror
        onCreateEditor={(editor) => { view.current = editor; }}
        onUpdate={(update) => {
          if (onSelection && (update.selectionSet || update.docChanged)) {
            const { from, to } = update.state.selection.main;
            onSelection(update.state.doc.sliceString(from, to));
          }
        }}
        value={value}
        height={height}
        theme="light"
        autoFocus={autoFocus}
        readOnly={readOnly}
        editable={!readOnly}
        placeholder={placeholder}
        aria-label={ariaLabel}
        basicSetup={{
          lineNumbers: true,
          foldGutter: false,
          highlightActiveLine: !readOnly,
          highlightActiveLineGutter: false,
          autocompletion: true,
          bracketMatching: true,
          closeBrackets: true,
          indentOnInput: true,
          tabSize: 2,
        }}
        extensions={[
          ...(wrap ? [EditorView.lineWrapping] : []),
          sql({ dialect: PostgreSQL, schema: schema ?? {}, upperCaseKeywords: false }),
        ]}
        onChange={(next) => onChange?.(next)}
      />
    </div>
  );
}
