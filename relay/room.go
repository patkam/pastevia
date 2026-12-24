package main

import (
	"errors"
	"time"
)

var errRoomAbuse = errors.New("room abuse")

type room struct {
	code           string
	opener, joiner *session
	bytes          int
	timer          *time.Timer
}

func roomCap(base, allowed int) int {
	return max(base, allowed)
}

func (r *room) other(sess *session) *session {
	if r.opener == sess {
		return r.joiner
	}
	return r.opener
}

func (s *Server) openRoom(sess *session, code string) error {
	s.mu.Lock()
	old := sess.room
	held := s.rooms[code]
	if held != nil || (old == nil && len(s.rooms) >= roomCap(s.lim.MaxRooms, len(s.allow))) {
		s.mu.Unlock()
		if held != nil && held != old {
			return s.countFail(sess, roomTaken)
		}
		sess.reply(roomErrorFrame(roomTaken))
		return nil
	}
	var ended []*session
	if old != nil {
		for _, m := range s.dropRoom(old) {
			if m != sess {
				ended = append(ended, m)
			}
		}
	}
	r := &room{code: code, opener: sess}
	r.timer = time.AfterFunc(s.lim.RoomTTL, func() { s.endRoom(r) })
	s.rooms[code] = r
	sess.room = r
	s.mu.Unlock()
	notifyEnded(ended)
	return nil
}

func (s *Server) countFail(sess *session, reason byte) error {
	if sess.fails++; sess.fails >= s.lim.RoomFails {
		return errRoomAbuse
	}
	sess.reply(roomErrorFrame(reason))
	return nil
}

func (s *Server) joinRoom(sess *session, code string) error {
	s.mu.Lock()
	r := s.rooms[code]
	var reason byte
	switch {
	case r == nil:
		reason = roomUnknown
	case r.joiner != nil || r.opener == sess || sess.room != nil:
		reason = roomTaken
	default:
		r.joiner = sess
		sess.room = r
		opener := r.opener
		s.mu.Unlock()
		sess.reply(roomPeerFrame(opener.id))
		opener.reply(roomPeerFrame(sess.id))
		return nil
	}
	s.mu.Unlock()
	return s.countFail(sess, reason)
}

func (s *Server) endRoom(r *room) {
	s.mu.Lock()
	ended := s.dropRoom(r)
	s.mu.Unlock()
	notifyEnded(ended)
}

func (s *Server) dropRoom(r *room) []*session {
	if s.rooms[r.code] != r {
		return nil
	}
	delete(s.rooms, r.code)
	r.timer.Stop()
	var members []*session
	for _, m := range []*session{r.opener, r.joiner} {
		if m != nil && m.room == r {
			m.room = nil
			members = append(members, m)
		}
	}
	return members
}

func notifyEnded(members []*session) {
	for _, m := range members {
		m.offer(roomErrorFrame(roomExpired))
	}
}

func (s *Server) roomRoute(from, target *session, payload []byte) bool {
	s.mu.Lock()
	r := from.room
	if r == nil || r.joiner == nil || target == nil || r.other(from) != target || target.room != r {
		s.mu.Unlock()
		return false
	}
	r.bytes += len(payload)
	over := r.bytes > s.lim.RoomBytes
	s.mu.Unlock()
	if over {
		s.endRoom(r)
		return false
	}
	return true
}
