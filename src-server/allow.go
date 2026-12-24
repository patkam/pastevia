package main

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"sync"
)

type feed struct {
	mu    sync.Mutex
	path  string
	stale bool
}

func (f *feed) write(ctx context.Context, st *store) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.stale = true
	ids, err := st.everyDevice(ctx)
	if err != nil {
		return err
	}
	var body strings.Builder
	for _, id := range ids {
		body.WriteString(id)
		body.WriteByte('\n')
	}
	if err := replace(f.path, body.String()); err != nil {
		return err
	}
	f.stale = false
	return nil
}

func (f *feed) behind() bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.stale
}

func replace(path, body string) (err error) {
	tmp, err := os.CreateTemp(filepath.Dir(path), ".allow-*")
	if err != nil {
		return err
	}
	defer func() {
		if err != nil {
			_ = os.Remove(tmp.Name())
		}
	}()
	_, werr := tmp.WriteString(body)
	for _, err := range []error{werr, tmp.Chmod(0o644), tmp.Sync(), tmp.Close()} {
		if err != nil {
			return err
		}
	}
	return os.Rename(tmp.Name(), path)
}
