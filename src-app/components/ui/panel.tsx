import { cn } from "cn";
import type { ComponentProps, ReactNode } from "react";

export function Card({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      className={cn("rounded-md border bg-surface p-3.5", className)}
      {...props}
    />
  );
}

export function Panel({
  id,
  title,
  actions,
  children,
}: {
  id: string;
  title: string;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-labelledby={id} className="rounded-md border bg-surface">
      <div className="flex min-h-11 flex-wrap items-center gap-2 border-b px-3.5 py-1.5">
        <h2 id={id} tabIndex={-1} className="min-w-0 flex-1 outline-none">
          {title}
        </h2>
        {actions}
      </div>
      <div className="flex flex-col gap-3 p-3.5">{children}</div>
    </section>
  );
}

export function PageHeader({
  title,
  children,
}: {
  title: string;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-h-10 flex-wrap items-center justify-between gap-x-4 gap-y-1 border-b pb-2.5">
      <h2 className="text-base">{title}</h2>
      <div className="text-sm">{children}</div>
    </div>
  );
}
