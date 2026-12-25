import type { VariantProps } from "class-variance-authority";
import { cn } from "cn";
import type { ComponentProps } from "react";
import { buttonVariants } from "./button";

function LinkButton({
  className,
  variant,
  ...props
}: ComponentProps<"a"> & Pick<VariantProps<typeof buttonVariants>, "variant">) {
  return (
    <a
      data-slot="button"
      className={cn(
        buttonVariants({ variant }),
        "h-auto min-h-11 max-w-full shrink px-4.5 py-2 text-base whitespace-normal select-auto [overflow-wrap:anywhere]",
        className,
      )}
      {...props}
    />
  );
}

export { LinkButton };
