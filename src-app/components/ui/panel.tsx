import { cn } from "cn";
import type { ReactNode } from "react";
import {
  Card,
  CardAction,
  CardContent,
  CardFooter,
  CardHeader,
  CardTitle,
} from "./card";
import { ScrollArea } from "./scroll-area";

export function Panel({
  id,
  title,
  actions,
  toolbar,
  footer,
  className,
  children,
}: {
  id: string;
  title: string;
  actions?: ReactNode;
  toolbar?: ReactNode;
  footer?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <Card
      role="region"
      aria-labelledby={id}
      className={cn("boxed:min-h-0", className)}
    >
      <CardHeader>
        <CardTitle id={id} tabIndex={-1}>
          {title}
        </CardTitle>
        {actions && <CardAction>{actions}</CardAction>}
      </CardHeader>
      {toolbar && (
        <div className="shrink-0 border-b px-3.5 py-2.5">{toolbar}</div>
      )}
      <ScrollArea className="flex-auto">
        <CardContent>{children}</CardContent>
      </ScrollArea>
      {footer && <CardFooter>{footer}</CardFooter>}
    </Card>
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
    <div className="flex min-h-11 shrink-0 flex-wrap items-center justify-between gap-x-4 border-b pb-2 text-sm">
      <h2 className="text-base font-semibold">{title}</h2>
      {children}
    </div>
  );
}
