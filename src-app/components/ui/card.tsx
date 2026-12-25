import { cn } from "cn";
import type { ComponentProps } from "react";

function Card({
  className,
  render = "div",
  ...props
}: ComponentProps<"div"> & { render?: "div" | "li" }) {
  const Element = render as "div";
  return (
    <Element
      data-slot="card"
      className={cn(
        "flex min-w-0 flex-col overflow-hidden rounded-md border bg-surface text-foreground",
        className,
      )}
      {...props}
    />
  );
}

function CardHeader({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      data-slot="card-header"
      className={cn(
        "flex min-h-11 shrink-0 flex-wrap items-center gap-2 border-b px-3.5 py-1.5",
        className,
      )}
      {...props}
    />
  );
}

function CardTitle({ className, children, ...props }: ComponentProps<"h2">) {
  return (
    <h2
      data-slot="card-title"
      className={cn(
        "min-w-0 flex-1 text-sm font-semibold outline-none",
        className,
      )}
      {...props}
    >
      {children}
    </h2>
  );
}

function CardDescription({ className, ...props }: ComponentProps<"p">) {
  return (
    <p
      data-slot="card-description"
      className={cn("text-sm text-muted-foreground", className)}
      {...props}
    />
  );
}

function CardAction({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      data-slot="card-action"
      className={cn("flex flex-wrap items-center gap-2", className)}
      {...props}
    />
  );
}

function CardContent({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      data-slot="card-content"
      className={cn("flex flex-col gap-3 p-3.5", className)}
      {...props}
    />
  );
}

function CardFooter({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      data-slot="card-footer"
      className={cn(
        "flex shrink-0 flex-wrap items-center gap-2 border-t px-3.5 py-2.5",
        className,
      )}
      {...props}
    />
  );
}

export {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
};
