import type { ReactNode } from 'react';
import { cx } from '../lib/format';

export interface TableColumn<T> {
  key: string;
  header: ReactNode;
  render: (row: T, index: number) => ReactNode;
  align?: 'left' | 'right';
  className?: string;
  headClassName?: string;
}

export function DataTable<T>({
  columns,
  rows,
  getRowKey,
  onRowClick,
  activeKey,
  minWidth = 'min-w-[720px]',
  maxHeight,
  className,
  rowClassName,
  footer,
}: {
  columns: TableColumn<T>[];
  rows: T[];
  getRowKey: (row: T, index: number) => string;
  onRowClick?: (row: T, index: number) => void;
  activeKey?: string;
  minWidth?: string;
  maxHeight?: string;
  className?: string;
  rowClassName?: (row: T, index: number) => string | undefined;
  footer?: ReactNode;
}) {
  return (
    <div
      className={cx(
        'min-w-0 overflow-hidden rounded-panel border border-line bg-surface',
        className,
      )}
    >
      <div className="overflow-auto" style={maxHeight ? { maxHeight } : undefined}>
        <table className={cx('w-full border-collapse text-left text-sm', minWidth)}>
          <thead>
            <tr className="border-b border-line bg-surface">
              {columns.map((col) => (
                <th
                  key={col.key}
                  scope="col"
                  className={cx(
                    'mono-label px-3 py-2.5 font-medium whitespace-nowrap',
                    col.align === 'right' && 'text-right',
                    col.headClassName,
                  )}
                >
                  {col.header}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row, index) => {
              const key = getRowKey(row, index);
              const clickable = Boolean(onRowClick);
              const active = activeKey !== undefined && activeKey === key;
              return (
                <tr
                  key={key}
                  tabIndex={clickable ? 0 : undefined}
                  aria-selected={clickable ? active : undefined}
                  onClick={clickable ? () => onRowClick?.(row, index) : undefined}
                  onKeyDown={
                    clickable
                      ? (event) => {
                          if (event.key === 'Enter' || event.key === ' ') {
                            event.preventDefault();
                            onRowClick?.(row, index);
                          }
                        }
                      : undefined
                  }
                  className={cx(
                    'border-b border-line transition-colors duration-150 ease-out-soft last:border-b-0',
                    clickable && 'cursor-pointer hover:bg-sunk/60',
                    active && 'bg-accent-soft/60 hover:bg-accent-soft/80',
                    rowClassName?.(row, index),
                  )}
                >
                  {columns.map((col) => (
                    <td
                      key={col.key}
                      className={cx(
                        'px-3 py-2.5 align-middle text-ink',
                        col.align === 'right' && 'text-right tabular-nums',
                        col.className,
                      )}
                    >
                      {col.render(row, index)}
                    </td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {footer ? (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line bg-paper px-3 py-2 text-xs text-ink-3">
          {footer}
        </div>
      ) : null}
    </div>
  );
}
