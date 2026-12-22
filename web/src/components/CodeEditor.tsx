import CodeMirror from '@uiw/react-codemirror';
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
  className,
  autoFocus = false,
}: CodeEditorProps) {
  return (
    <div
      className={cx('pogdb-editor overflow-hidden rounded-panel border border-line bg-surface', className)}
      onKeyDownCapture={(event) => {
        if (onRun && (event.metaKey || event.ctrlKey) && event.key === 'Enter') {
          event.preventDefault();
          event.stopPropagation();
          onRun();
        }
      }}
    >
      <CodeMirror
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
        extensions={[sql({ dialect: PostgreSQL, schema: schema ?? {}, upperCaseKeywords: false })]}
        onChange={(next) => onChange?.(next)}
      />
    </div>
  );
}
