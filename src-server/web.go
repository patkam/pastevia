package main

import (
	"context"
	"crypto/subtle"
	"crypto/tls"
	"errors"
	"html/template"
	"net/http"
)

const (
	callbackPath = "/v1/oidc/callback"
	stateCookie  = "__Host-pastevia-login"
)

var page = template.Must(template.New("page").Parse(`<!doctype html>
<html lang="th">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Pastevia</title>
<h1>{{.Thai}}</h1>
<p lang="en">{{.English}}</p>
{{if .Device}}<p>{{.Device}}</p>
<p>ถ้าคุณไม่ได้เริ่มลงชื่อเข้าใช้บนเครื่องนี้เอง ให้นำเครื่องนี้ออกในแอป Pastevia และอย่าพิมพ์รหัสใดที่ผู้อื่นส่งให้</p>
<p lang="en">If you did not start this sign-in yourself, remove this device in the Pastevia app and do not type any code someone sends you.</p>
{{end}}</html>
`))

type message struct{ Thai, English, Device string }

func webTLS(cert tls.Certificate) *tls.Config {
	return &tls.Config{
		Certificates:           []tls.Certificate{cert},
		MinVersion:             tls.VersionTLS13,
		NextProtos:             []string{"http/1.1"},
		SessionTicketsDisabled: true,
	}
}

func (s *server) webHandler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /v1/login/{id}/go", s.toGoogle)
	mux.HandleFunc("GET "+callbackPath, s.fromGoogle)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("Content-Security-Policy", "default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer")
		h.Set("Cache-Control", "no-store")
		h.Set("Strict-Transport-Security", "max-age=2592000")
		mux.ServeHTTP(w, r)
	})
}

func show(w http.ResponseWriter, status int, m message) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.WriteHeader(status)
	_ = page.Execute(w, m)
}

func expired(w http.ResponseWriter) {
	show(w, http.StatusNotFound, message{
		Thai:    "ลิงก์นี้หมดอายุหรือใช้ไปแล้ว เริ่มลงชื่อเข้าใช้ใหม่ในแอป Pastevia",
		English: "This link has expired or was already used. Start again in the Pastevia app.",
	})
}

func (s *server) toGoogle(w http.ResponseWriter, r *http.Request) {
	l, err := s.st.openLogin(r.Context(), r.PathValue("id"))
	if err != nil {
		expired(w)
		return
	}
	http.SetCookie(w, &http.Cookie{
		Name: stateCookie, Value: l.state, Path: "/", MaxAge: int(s.lim.loginTTL.Seconds()),
		Secure: true, HttpOnly: true, SameSite: http.SameSiteLaxMode,
	})
	http.Redirect(w, r, s.google.page(l), http.StatusFound)
}

func (s *server) fromGoogle(w http.ResponseWriter, r *http.Request) {
	query := r.URL.Query()
	state := query.Get("state")
	cookie, err := r.Cookie(stateCookie)
	if err != nil || state == "" || subtle.ConstantTimeCompare([]byte(cookie.Value), []byte(state)) != 1 {
		expired(w)
		return
	}
	http.SetCookie(w, &http.Cookie{Name: stateCookie, Path: "/", MaxAge: -1, Secure: true, HttpOnly: true})
	ctx := context.WithoutCancel(r.Context())
	l, err := s.st.takeLogin(ctx, state)
	if err != nil {
		expired(w)
		return
	}
	reason := s.finish(ctx, l, query.Get("code"))
	if reason == "" {
		s.log.Info("login-done", "peer", l.fp[:8])
		s.publish()
		show(w, http.StatusOK, message{
			Thai:    "ลงชื่อเข้าใช้แล้ว กลับไปที่แอป Pastevia ได้เลย",
			English: "Signed in. You can return to the Pastevia app.",
			Device:  l.name,
		})
		return
	}
	s.log.Info("login-failed", "peer", l.fp[:8], "reason", reason)
	if err := s.st.failLogin(ctx, l.id, reason); err != nil {
		s.log.Error("failed", "reason", "storage")
	}
	m := message{
		Thai:    "ลงชื่อเข้าใช้ไม่สำเร็จ ลองใหม่ในแอป Pastevia",
		English: "Sign-in did not finish. Try again in the Pastevia app.",
	}
	if reason == reasonFull {
		m = message{
			Thai:    "บัญชีนี้มีอุปกรณ์ครบจำนวนแล้ว นำเครื่องที่ไม่ใช้ออกก่อน",
			English: "This account already has the most devices allowed. Remove one first.",
		}
	}
	show(w, http.StatusForbidden, m)
}

func (s *server) finish(ctx context.Context, l login, code string) string {
	if code == "" {
		return reasonDenied
	}
	sub, err := s.google.subject(ctx, l, code)
	if err != nil {
		return reasonGoogle
	}
	switch err := s.st.bind(ctx, l, sub); {
	case err == nil:
		return ""
	case errors.Is(err, errFull):
		return reasonFull
	case errors.Is(err, errBound):
		return reasonBound
	}
	return "storage"
}
