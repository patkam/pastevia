import { Toggle as TogglePrimitive } from "@base-ui/react/toggle";
import { ToggleGroup as ToggleGroupPrimitive } from "@base-ui/react/toggle-group";
import { cn } from "cn";

function ToggleGroup<T extends string>({
  className,
  ...props
}: ToggleGroupPrimitive.Props<T>) {
  return (
    <ToggleGroupPrimitive
      data-slot="toggle-group"
      className={cn("flex gap-0.5 rounded-md bg-track p-[3px]", className)}
      {...props}
    />
  );
}

function ToggleGroupItem<T extends string>({
  className,
  ...props
}: TogglePrimitive.Props<T>) {
  return (
    <TogglePrimitive
      data-slot="toggle-group-item"
      className={cn(
        "inline-flex h-7 items-center justify-center rounded-xs border border-transparent px-2.5 text-[0.8rem] whitespace-nowrap text-soft outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring data-pressed:border-control data-pressed:bg-surface data-pressed:font-semibold data-pressed:text-foreground pointer-coarse:min-h-11 pointer-coarse:min-w-11",
        className,
      )}
      {...props}
    />
  );
}

export { ToggleGroup, ToggleGroupItem };
