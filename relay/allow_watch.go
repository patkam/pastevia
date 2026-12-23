package main

import (
	"os"
	"time"
)

const allowCheck = 5 * time.Second

type allowFile struct {
	path string
	seen os.FileInfo
	lost bool
}

func (f *allowFile) next() (map[deviceID]struct{}, bool, error) {
	st, err := os.Stat(f.path)
	if err != nil {
		again := f.lost
		f.lost = true
		return nil, !again, err
	}
	if !f.lost && f.seen != nil && os.SameFile(st, f.seen) && st.ModTime().Equal(f.seen.ModTime()) && st.Size() == f.seen.Size() {
		return nil, false, nil
	}
	f.lost = false
	f.seen = st
	allow, err := loadAllow(f.path)
	return allow, true, err
}

func (s *Server) lists(id deviceID) bool {
	_, ok := s.allow[id]
	return ok || s.allow == nil
}

func (s *Server) allowed(id deviceID) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.lists(id)
}

func (s *Server) setAllow(allow map[deviceID]struct{}) {
	s.mu.Lock()
	s.allow = allow
	var removed []*session
	for id, sess := range s.routes {
		if !s.lists(id) {
			removed = append(removed, sess)
		}
	}
	s.mu.Unlock()
	for _, sess := range removed {
		sess.close("removed")
	}
}

func (s *Server) watchAllow(f *allowFile, every time.Duration) {
	tick := time.NewTicker(every)
	defer tick.Stop()
	for range tick.C {
		s.mu.Lock()
		closed := s.closed
		s.mu.Unlock()
		if closed {
			return
		}
		allow, changed, err := f.next()
		switch {
		case !changed:
		case err != nil:
			s.log.Info("allow-kept", "error", err.Error())
		default:
			s.setAllow(allow)
			s.log.Info("allow-reloaded", "devices", len(allow))
		}
	}
}
