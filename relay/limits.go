package main

import "time"

type Limits struct {
	MaxFrame, MaxPeers, MaxConns, MaxPerIP, Queue int
	Handshake, Idle, Write                        time.Duration
	Burst, Refill, MinCost, QueueBytes            int
	MaxRooms, RoomBytes, RoomFails                int
	RoomTTL                                       time.Duration
}

func DefaultLimits() Limits {
	return Limits{
		MaxFrame:   maxFrame,
		MaxPeers:   64,
		MaxConns:   1024,
		MaxPerIP:   16,
		Queue:      32,
		Handshake:  10 * time.Second,
		Idle:       90 * time.Second,
		Write:      10 * time.Second,
		Burst:      4 << 20,
		Refill:     2 << 20,
		MinCost:    1024,
		QueueBytes: 1 << 20,
		MaxRooms:   256,
		RoomBytes:  64 << 10,
		RoomFails:  3,
		RoomTTL:    2 * time.Minute,
	}
}

type bucket struct {
	burst, refill, minCost float64
	tokens                 float64
	last                   time.Time
}

func newBucket(burst, refill, minCost int) *bucket {
	return &bucket{
		burst:   float64(burst),
		refill:  float64(refill),
		minCost: float64(minCost),
		tokens:  float64(burst),
		last:    time.Now(),
	}
}

func (b *bucket) wait(n int) {
	cost := max(float64(n), b.minCost)
	now := time.Now()
	b.tokens = min(b.burst, b.tokens+now.Sub(b.last).Seconds()*b.refill)
	b.last = now
	b.tokens -= cost
	if b.tokens < 0 {
		time.Sleep(time.Duration(-b.tokens / b.refill * float64(time.Second)))
	}
}
