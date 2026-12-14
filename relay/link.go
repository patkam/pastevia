package main

import (
	"context"
	"errors"
	"net"
	"time"

	"github.com/coder/websocket"
)

type link interface {
	read(max int, deadline time.Time) ([]byte, error)
	write(body []byte, deadline time.Time) error
	close() error
}

type tcpLink struct {
	conn net.Conn
}

func (l tcpLink) read(max int, deadline time.Time) ([]byte, error) {
	_ = l.conn.SetReadDeadline(deadline)
	return readFrame(l.conn, max)
}

func (l tcpLink) write(body []byte, deadline time.Time) error {
	_ = l.conn.SetWriteDeadline(deadline)
	return writeFrame(l.conn, body)
}

func (l tcpLink) close() error {
	return l.conn.Close()
}

type wsLink struct {
	conn *websocket.Conn
}

func (l wsLink) read(max int, deadline time.Time) ([]byte, error) {
	ctx, cancel := context.WithDeadline(context.Background(), deadline)
	defer cancel()
	typ, body, err := l.conn.Read(ctx)
	if err != nil {
		if ctx.Err() != nil {
			return nil, context.DeadlineExceeded
		}
		if errors.Is(err, websocket.ErrMessageTooBig) {
			return nil, errBadFrame
		}
		return nil, err
	}
	if typ != websocket.MessageBinary || len(body) == 0 || len(body) > max {
		return nil, errBadFrame
	}
	return body, nil
}

func (l wsLink) write(body []byte, deadline time.Time) error {
	if len(body) == 0 || len(body) > maxFrame {
		return errBadFrame
	}
	ctx, cancel := context.WithDeadline(context.Background(), deadline)
	defer cancel()
	return l.conn.Write(ctx, websocket.MessageBinary, body)
}

func (l wsLink) close() error {
	return l.conn.CloseNow()
}
