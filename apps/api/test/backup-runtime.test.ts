import { describe, expect, it } from "vitest";
import { postgresDockerArguments, resolvePostgresDockerContainer } from "../src/phase5.js";

describe("PostgreSQL Docker backup runtime", () => {
  it("requires one explicit safe container for dump, verify and restore", () => {
    const container = resolvePostgresDockerContainer("double-library-db");
    expect(postgresDockerArguments("pg_dump", ["-Fc"], container)).toEqual([
      "exec", "double-library-db", "pg_dump", "-Fc",
    ]);
    expect(postgresDockerArguments("pg_restore", ["--list"], container)).toEqual([
      "exec", "-i", "double-library-db", "pg_restore", "--list",
    ]);
    expect(postgresDockerArguments("pg_restore", ["--clean"], container)).toEqual([
      "exec", "-i", "double-library-db", "pg_restore", "--clean",
    ]);
    // Safety backups call the same createBackupFile/pg_dump path.
    expect(postgresDockerArguments("pg_dump", ["--no-owner"], container)[1]).toBe(container);
  });

  it.each(["", "bad name", "db;rm", "../postgres", "-postgres", "postgres/other"])(
    "rejects an unsafe or missing container: %j",
    (value) => expect(() => resolvePostgresDockerContainer(value)).toThrow(/BACKUP_RUNTIME_/),
  );

  it("does not include credentials or connection URLs in configuration errors", () => {
    let message = "";
    try { resolvePostgresDockerContainer("bad name"); } catch (error) { message = (error as Error).message; }
    expect(message).not.toMatch(/postgresql:|password|DATABASE_URL/i);
  });
});
