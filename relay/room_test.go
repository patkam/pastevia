package main

import (
	"bytes"
	"io"
	"log/slog"
	"testing"
	"time"
)

func roomLimits() Limits {
	lim := fastLimits()
	lim.RoomTTL = 300 * time.Millisecond
	return lim
}

func roomFrame(kind byte, code string) []byte {
	return append([]byte{kind}, code...)
}

func (c *client) open(code string) { c.raw(roomFrame(kindRoomOpen, code)) }
func (c *client) join(code string) { c.raw(roomFrame(kindRoomJoin, code)) }

func expect(t *testing.T, c *client, want []byte, what string) {
	t.Helper()
	if got := c.next(t); !bytes.Equal(got, want) {
		t.Fatalf("%s: got %x want %x", what, got, want)
	}
}

func roomPair(t *testing.T, addr string, pin [32]byte, code string) (*client, *client) {
	t.Helper()
	a, b := joined(t, addr, pin), joined(t, addr, pin)
	a.open(code)
	a.ping()
	expect(t, a, []byte{kindPong}, "opener pong")
	b.join(code)
	expect(t, a, roomPeerFrame(b.id()), "opener peer")
	expect(t, b, roomPeerFrame(a.id()), "joiner peer")
	return a, b
}

func TestRoomPairsTwoStrangers(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a, b := roomPair(t, addr, pin, "AAAAAAAA")
	payload := randomBytes(t, 100)
	b.send(a.id(), payload)
	expect(t, a, deliverFrame(b.id(), payload), "to opener")
	a.send(b.id(), payload)
	expect(t, b, deliverFrame(a.id(), payload), "to joiner")
}

func TestRoomDuplicateOpenKeepsFirst(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a, b, c := joined(t, addr, pin), joined(t, addr, pin), joined(t, addr, pin)
	a.open("AAAAAAAA")
	a.ping()
	expect(t, a, []byte{kindPong}, "pong")
	c.open("AAAAAAAA")
	expect(t, c, roomErrorFrame(roomTaken), "duplicate open")
	b.join("AAAAAAAA")
	expect(t, b, roomPeerFrame(a.id()), "joiner reaches first opener")
}

func TestRoomSecondJoinTaken(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	roomPair(t, addr, pin, "AAAAAAAA")
	c := joined(t, addr, pin)
	c.join("AAAAAAAA")
	expect(t, c, roomErrorFrame(roomTaken), "second join")
}

func TestRoomUnknownJoin(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	c := joined(t, addr, pin)
	c.join("BBBBBBBB")
	expect(t, c, roomErrorFrame(roomUnknown), "unknown")
}

func TestRoomOwnRoomJoinTaken(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a := joined(t, addr, pin)
	a.open("AAAAAAAA")
	a.join("AAAAAAAA")
	expect(t, a, roomErrorFrame(roomTaken), "own room")
}

func TestRoomThreeFailedJoinsClose(t *testing.T) {
	addr, pin, logs := startServer(t, roomLimits())
	c := joined(t, addr, pin)
	for range 2 {
		c.join("BBBBBBBB")
		expect(t, c, roomErrorFrame(roomUnknown), "unknown")
	}
	c.join("BBBBBBBB")
	if !c.closed(t) {
		t.Fatal("third failed join kept the session")
	}
	time.Sleep(50 * time.Millisecond)
	found := false
	for _, rec := range logLines(t, logs, "closed") {
		if rec["reason"] == "room-abuse" {
			found = true
		}
	}
	if !found {
		t.Fatal("no room-abuse close logged")
	}
}

func TestRoomExpires(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a, b := roomPair(t, addr, pin, "AAAAAAAA")
	expect(t, a, roomErrorFrame(roomExpired), "opener expired")
	expect(t, b, roomErrorFrame(roomExpired), "joiner expired")
	b.send(a.id(), []byte{1})
	expect(t, b, nackFrame(a.id(), nackUndeliverable), "after expiry")
}

func TestRoomOpenerCloseEndsRoom(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a, b := roomPair(t, addr, pin, "AAAAAAAA")
	_ = a.conn.Close()
	expect(t, b, roomErrorFrame(roomExpired), "opener gone")
}

func TestRoomReopenEndsOldRoom(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a, b := roomPair(t, addr, pin, "AAAAAAAA")
	a.open("CCCCCCCC")
	expect(t, b, roomErrorFrame(roomExpired), "old room ended")
	if !a.quiet(t, 200*time.Millisecond) {
		t.Fatal("reopening opener was told its new room ended")
	}
	c := joined(t, addr, pin)
	c.join("AAAAAAAA")
	expect(t, c, roomErrorFrame(roomUnknown), "old code gone")
}

func TestRoomByteCap(t *testing.T) {
	lim := roomLimits()
	lim.RoomTTL = time.Minute
	lim.RoomBytes = 1000
	addr, pin, _ := startServer(t, lim)
	a, b := roomPair(t, addr, pin, "AAAAAAAA")
	first := randomBytes(t, 600)
	b.send(a.id(), first)
	expect(t, a, deliverFrame(b.id(), first), "under cap")
	b.send(a.id(), randomBytes(t, 600))
	got := [][]byte{b.next(t), b.next(t)}
	want := [][]byte{roomErrorFrame(roomExpired), nackFrame(a.id(), nackUndeliverable)}
	if !(bytes.Equal(got[0], want[0]) && bytes.Equal(got[1], want[1]) || bytes.Equal(got[0], want[1]) && bytes.Equal(got[1], want[0])) {
		t.Fatalf("over cap: %x", got)
	}
	expect(t, a, roomErrorFrame(roomExpired), "opener told")
}

func TestRoomExceptionNotInherited(t *testing.T) {
	lim := roomLimits()
	lim.RoomTTL = time.Minute
	addr, pin, _ := startServer(t, lim)
	a := joined(t, addr, pin)
	certB := p256Cert(t)
	b := newClientWith(t, addr, pin, certB)
	b.hello()
	a.open("AAAAAAAA")
	a.ping()
	expect(t, a, []byte{kindPong}, "opener pong")
	b.join("AAAAAAAA")
	expect(t, b, roomPeerFrame(a.id()), "joined")
	again := newClientWith(t, addr, pin, certB)
	again.hello()
	again.ping()
	expect(t, again, []byte{kindPong}, "replacement up")
	again.send(a.id(), []byte{1})
	expect(t, again, nackFrame(a.id(), nackUndeliverable), "replacement")
}

func TestRoomCap(t *testing.T) {
	lim := roomLimits()
	lim.MaxRooms = 1
	addr, pin, _ := startServer(t, lim)
	a, c := joined(t, addr, pin), joined(t, addr, pin)
	a.open("AAAAAAAA")
	a.ping()
	expect(t, a, []byte{kindPong}, "pong")
	c.open("BBBBBBBB")
	expect(t, c, roomErrorFrame(roomTaken), "cap")
}

func TestRoomCapAtLeastAllowList(t *testing.T) {
	if roomCap(256, 300) != 300 || roomCap(256, 10) != 256 {
		t.Fatal("roomCap")
	}
}

func TestEmptyHelloCannotRouteOutsideRoom(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	a := joined(t, addr, pin)
	b := joined(t, addr, pin, a.id())
	a.send(b.id(), []byte{1})
	expect(t, a, nackFrame(b.id(), nackUndeliverable), "no room")
}

func TestRoomFrameBadCodeCloses(t *testing.T) {
	addr, pin, _ := startServer(t, roomLimits())
	c := joined(t, addr, pin)
	c.open("AAAAAAA")
	if !c.closed(t) {
		t.Fatal("bad code kept open")
	}
}

func TestRoomTakenOpenKeepsOwnRoom(t *testing.T) {
	lim := roomLimits()
	lim.RoomTTL = time.Minute
	addr, pin, _ := startServer(t, lim)
	a, b := roomPair(t, addr, pin, "AAAAAAAA")
	c := joined(t, addr, pin)
	c.open("BBBBBBBB")
	c.ping()
	expect(t, c, []byte{kindPong}, "other opener pong")
	for _, code := range []string{"BBBBBBBB", "AAAAAAAA"} {
		a.open(code)
		expect(t, a, roomErrorFrame(roomTaken), code)
	}
	b.send(a.id(), []byte{7})
	expect(t, a, deliverFrame(b.id(), []byte{7}), "room still routes")
}

func TestRoomRouteMatchesSessionNotID(t *testing.T) {
	s := NewServer(p256Cert(t), roomLimits(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	a := &session{id: deviceID{1}}
	b := &session{id: deviceID{2}}
	r := &room{code: "AAAAAAAA", opener: a, joiner: b}
	a.room, b.room = r, r
	s.rooms[r.code] = r
	impostor := &session{id: b.id}
	if s.roomRoute(a, impostor, []byte{1}) {
		t.Fatal("opener routed to a session that only shares the joiner's id")
	}
	if s.roomRoute(impostor, a, []byte{1}) {
		t.Fatal("a session that only shares the joiner's id routed to the opener")
	}
	if !s.roomRoute(a, b, []byte{1}) || !s.roomRoute(b, a, []byte{1}) {
		t.Fatal("room members cannot route")
	}
}

func TestRoomGuessingByOpenIsCounted(t *testing.T) {
	lim := roomLimits()
	lim.RoomTTL = time.Minute
	addr, pin, logs := startServer(t, lim)
	for _, code := range []string{"AAAAAAAA", "BBBBBBBB"} {
		holder := joined(t, addr, pin)
		holder.open(code)
		holder.ping()
		expect(t, holder, []byte{kindPong}, "holder pong")
	}
	c := joined(t, addr, pin)
	c.open("AAAAAAAA")
	expect(t, c, roomErrorFrame(roomTaken), "first")
	c.join("CCCCCCCC")
	expect(t, c, roomErrorFrame(roomUnknown), "second")
	c.open("BBBBBBBB")
	if !c.closed(t) {
		t.Fatal("third wrong code kept the session")
	}
	if len(logs.Bytes()) == 0 {
		t.Fatal("nothing logged")
	}
}

func TestRoomCapAndOwnCodeAreNotGuesses(t *testing.T) {
	lim := roomLimits()
	lim.RoomTTL = time.Minute
	lim.MaxRooms = 1
	addr, pin, _ := startServer(t, lim)
	a, c := joined(t, addr, pin), joined(t, addr, pin)
	a.open("AAAAAAAA")
	for range 4 {
		a.open("AAAAAAAA")
		expect(t, a, roomErrorFrame(roomTaken), "own code")
		c.open("BBBBBBBB")
		expect(t, c, roomErrorFrame(roomTaken), "cap")
	}
}
