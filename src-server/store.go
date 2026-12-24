package main

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/url"
	"time"

	_ "modernc.org/sqlite"
)

const (
	loginPending = "pending"
	loginDone    = "done"
	loginFailed  = "failed"

	reasonDenied = "denied"
	reasonFull   = "full"
	reasonBound  = "bound"
	reasonGoogle = "google"
)

var (
	errNoAccount = errors.New("no-account")
	errNoDevice  = errors.New("no-device")
	errNoLogin   = errors.New("no-login")
	errBound     = errors.New("already-signed-in")
	errFull      = errors.New("account-full")
	errBusy      = errors.New("busy")
)

var migrations = []string{
	`CREATE TABLE accounts (
		id INTEGER PRIMARY KEY,
		google_sub TEXT NOT NULL UNIQUE,
		created INTEGER NOT NULL
	) STRICT;
	CREATE TABLE devices (
		fp TEXT PRIMARY KEY,
		account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
		name TEXT NOT NULL,
		created INTEGER NOT NULL,
		last_seen INTEGER NOT NULL
	) STRICT;
	CREATE INDEX devices_account ON devices(account_id);
	CREATE TABLE logins (
		id TEXT PRIMARY KEY,
		fp TEXT NOT NULL UNIQUE,
		name TEXT NOT NULL,
		state TEXT UNIQUE,
		nonce TEXT NOT NULL,
		pkce_verifier TEXT NOT NULL,
		expires INTEGER NOT NULL,
		result TEXT NOT NULL,
		reason TEXT NOT NULL
	) STRICT;`,
}

type store struct {
	db         *sql.DB
	now        func() time.Time
	maxDevices int
	maxLogins  int
}

type device struct {
	FP      string `json:"fp"`
	Name    string `json:"name"`
	Created int64  `json:"created"`
}

type login struct {
	id, fp, name, state, nonce, verifier string
	expires                              int64
	result, reason                       string
}

func openStore(path string, lim limits, now func() time.Time) (*store, error) {
	query := url.Values{"_txlock": {"immediate"}, "_pragma": {
		"busy_timeout(5000)", "journal_mode(WAL)", "foreign_keys(1)", "secure_delete(1)", "temp_store(MEMORY)",
	}}
	db, err := sql.Open("sqlite", (&url.URL{Scheme: "file", Opaque: url.PathEscape(path), RawQuery: query.Encode()}).String())
	if err != nil {
		return nil, err
	}
	db.SetMaxOpenConns(1)
	s := &store{db: db, now: now, maxDevices: lim.maxDevices, maxLogins: lim.maxLogins}
	if err := s.migrate(); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return s, nil
}

func (s *store) migrate() error {
	return s.tx(context.Background(), func(tx *sql.Tx) error {
		var version int
		if err := tx.QueryRow("PRAGMA user_version").Scan(&version); err != nil {
			return err
		}
		if version > len(migrations) {
			return fmt.Errorf("database version %d is newer than this server", version)
		}
		for _, step := range migrations[version:] {
			if _, err := tx.Exec(step); err != nil {
				return err
			}
		}
		_, err := tx.Exec(fmt.Sprintf("PRAGMA user_version = %d", len(migrations)))
		return err
	})
}

func (s *store) close() error {
	return s.db.Close()
}

func (s *store) tx(ctx context.Context, work func(*sql.Tx) error) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	if err := work(tx); err != nil {
		_ = tx.Rollback()
		return err
	}
	return tx.Commit()
}

func orElse(err, missing error) error {
	if errors.Is(err, sql.ErrNoRows) {
		return missing
	}
	return err
}

func accountOf(tx *sql.Tx, fp string) (int64, error) {
	var account int64
	err := tx.QueryRow("SELECT account_id FROM devices WHERE fp = ?", fp).Scan(&account)
	return account, orElse(err, errNoAccount)
}

func changedOne(res sql.Result, err, missing error) error {
	if err != nil {
		return err
	}
	if n, err := res.RowsAffected(); err != nil || n != 1 {
		return errors.Join(missing, err)
	}
	return nil
}

func (s *store) startLogin(ctx context.Context, l login) error {
	return s.tx(ctx, func(tx *sql.Tx) error {
		if _, err := accountOf(tx, l.fp); !errors.Is(err, errNoAccount) {
			if err == nil {
				return errBound
			}
			return err
		}
		if _, err := tx.Exec("DELETE FROM logins WHERE expires <= ? OR fp = ?", s.now().Unix(), l.fp); err != nil {
			return err
		}
		var open int
		if err := tx.QueryRow("SELECT count(*) FROM logins").Scan(&open); err != nil {
			return err
		}
		if open >= s.maxLogins {
			return errBusy
		}
		_, err := tx.Exec(`INSERT INTO logins (id, fp, name, state, nonce, pkce_verifier, expires, result, reason)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, '')`,
			l.id, l.fp, l.name, l.state, l.nonce, l.verifier, l.expires, loginPending)
		return err
	})
}

func (s *store) loginStatus(ctx context.Context, id, fp string) (string, string, error) {
	var result, reason string
	err := s.db.QueryRowContext(ctx, "SELECT result, reason FROM logins WHERE id = ? AND fp = ? AND expires > ?",
		id, fp, s.now().Unix()).Scan(&result, &reason)
	return result, reason, orElse(err, errNoLogin)
}

const loginColumns = "SELECT id, fp, name, state, nonce, pkce_verifier, expires FROM logins WHERE result = 'pending' AND expires > ? AND "

func scanLogin(row *sql.Row) (login, error) {
	var l login
	err := row.Scan(&l.id, &l.fp, &l.name, &l.state, &l.nonce, &l.verifier, &l.expires)
	return l, orElse(err, errNoLogin)
}

func (s *store) openLogin(ctx context.Context, id string) (login, error) {
	return scanLogin(s.db.QueryRowContext(ctx, loginColumns+"id = ? AND state IS NOT NULL", s.now().Unix(), id))
}

func (s *store) takeLogin(ctx context.Context, state string) (login, error) {
	var l login
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var err error
		if l, err = scanLogin(tx.QueryRow(loginColumns+"state = ?", s.now().Unix(), state)); err != nil {
			return err
		}
		_, err = tx.Exec("UPDATE logins SET state = NULL WHERE id = ?", l.id)
		return err
	})
	return l, err
}

func (s *store) failLogin(ctx context.Context, id, reason string) error {
	_, err := s.db.ExecContext(ctx, "UPDATE logins SET result = ?, reason = ? WHERE id = ? AND result = ?",
		loginFailed, reason, id, loginPending)
	return err
}

func (s *store) bind(ctx context.Context, l login, sub string) error {
	now := s.now().Unix()
	return s.tx(ctx, func(tx *sql.Tx) error {
		if _, err := accountOf(tx, l.fp); !errors.Is(err, errNoAccount) {
			if err == nil {
				return errBound
			}
			return err
		}
		res, err := tx.Exec("UPDATE logins SET result = ? WHERE id = ? AND fp = ? AND result = ? AND expires > ?",
			loginDone, l.id, l.fp, loginPending, now)
		if err := changedOne(res, err, errNoLogin); err != nil {
			return err
		}
		var account int64
		if err := tx.QueryRow(`INSERT INTO accounts (google_sub, created) VALUES (?, ?)
			ON CONFLICT (google_sub) DO UPDATE SET google_sub = excluded.google_sub RETURNING id`, sub, now).Scan(&account); err != nil {
			return err
		}
		var held int
		if err := tx.QueryRow("SELECT count(*) FROM devices WHERE account_id = ?", account).Scan(&held); err != nil {
			return err
		}
		if held >= s.maxDevices {
			return errFull
		}
		_, err = tx.Exec("INSERT INTO devices (fp, account_id, name, created, last_seen) VALUES (?, ?, ?, ?, ?)",
			l.fp, account, l.name, now, day(now))
		return err
	})
}

func day(unix int64) int64 {
	return unix - unix%86400
}

func (s *store) seen(ctx context.Context, fp string) error {
	today := day(s.now().Unix())
	_, err := s.db.ExecContext(ctx, "UPDATE devices SET last_seen = ? WHERE fp = ? AND last_seen <> ?", today, fp, today)
	return err
}

func (s *store) devices(ctx context.Context, fp string) ([]device, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT fp, name, created FROM devices
		WHERE account_id = (SELECT account_id FROM devices WHERE fp = ?) ORDER BY created, fp`, fp)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []device
	for rows.Next() {
		var d device
		if err := rows.Scan(&d.FP, &d.Name, &d.Created); err != nil {
			return nil, err
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if len(out) == 0 {
		return nil, errNoAccount
	}
	return out, nil
}

func (s *store) rename(ctx context.Context, fp, name string) error {
	res, err := s.db.ExecContext(ctx, "UPDATE devices SET name = ? WHERE fp = ?", name, fp)
	return changedOne(res, err, errNoAccount)
}

func (s *store) removeDevice(ctx context.Context, caller, fp string) error {
	return s.tx(ctx, func(tx *sql.Tx) error {
		account, err := accountOf(tx, caller)
		if err != nil {
			return err
		}
		res, err := tx.Exec("DELETE FROM devices WHERE fp = ? AND account_id = ?", fp, account)
		if err := changedOne(res, err, errNoDevice); err != nil {
			return err
		}
		if _, err := tx.Exec("DELETE FROM logins WHERE fp = ?", fp); err != nil {
			return err
		}
		_, err = tx.Exec("DELETE FROM accounts WHERE id = ? AND NOT EXISTS (SELECT 1 FROM devices WHERE account_id = ?)", account, account)
		return err
	})
}

func (s *store) deleteAccount(ctx context.Context, caller string) error {
	return s.tx(ctx, func(tx *sql.Tx) error {
		account, err := accountOf(tx, caller)
		if err != nil {
			return err
		}
		if _, err := tx.Exec("DELETE FROM logins WHERE fp IN (SELECT fp FROM devices WHERE account_id = ?)", account); err != nil {
			return err
		}
		_, err = tx.Exec("DELETE FROM accounts WHERE id = ?", account)
		return err
	})
}

func (s *store) purge(ctx context.Context) error {
	_, err := s.db.ExecContext(ctx, "DELETE FROM logins WHERE expires <= ?", s.now().Unix())
	return err
}

func (s *store) everyDevice(ctx context.Context) ([]string, error) {
	rows, err := s.db.QueryContext(ctx, "SELECT fp FROM devices ORDER BY fp")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var fp string
		if err := rows.Scan(&fp); err != nil {
			return nil, err
		}
		out = append(out, fp)
	}
	return out, rows.Err()
}
