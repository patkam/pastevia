import { render, screen, within } from "@testing-library/react";
import App from "./App";

it("shows the app heading inside the main landmark", () => {
  render(<App />);
  const main = screen.getByRole("main");
  expect(
    within(main).getByRole("heading", { level: 1, name: "Pastevia" }),
  ).toBeInTheDocument();
});

it("shows the empty-state status text", () => {
  render(<App />);
  expect(screen.getByText("ยังไม่มีอุปกรณ์ที่เชื่อมต่อ")).toBeInTheDocument();
});
