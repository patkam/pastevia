package main

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"unicode"
	"unicode/utf8"
)

const maxName = 64

var errBadCert = errors.New("client certificate must be one ECDSA P-256 certificate")

type relayInfo struct {
	Addr string `json:"addr"`
	Pin  string `json:"pin"`
}

func verifyDeviceCert(raw [][]byte, _ [][]*x509.Certificate) error {
	if len(raw) != 1 {
		return errBadCert
	}
	cert, err := x509.ParseCertificate(raw[0])
	if err != nil {
		return errBadCert
	}
	key, ok := cert.PublicKey.(*ecdsa.PublicKey)
	if !ok || key.Curve != elliptic.P256() {
		return errBadCert
	}
	return nil
}

func apiTLS(cert tls.Certificate) *tls.Config {
	cfg := webTLS(cert)
	cfg.ClientAuth = tls.RequireAnyClientCert
	cfg.VerifyPeerCertificate = verifyDeviceCert
	return cfg
}

func validName(name string) bool {
	if !utf8.ValidString(name) || utf8.RuneCountInString(name) > maxName {
		return false
	}
	seen := false
	for _, r := range name {
		if !unicode.IsPrint(r) {
			return false
		}
		seen = seen || !unicode.IsSpace(r)
	}
	return seen
}

func validFP(fp string) bool {
	raw, err := hex.DecodeString(fp)
	return err == nil && len(raw) == sha256.Size && hex.EncodeToString(raw) == fp
}

type call func(w http.ResponseWriter, r *http.Request, fp string) error

func (s *server) apiHandler() http.Handler {
	mux := http.NewServeMux()
	for pattern, serve := range map[string]call{
		"POST /v1/login":          s.startLogin,
		"GET /v1/login/{id}":      s.loginStatus,
		"GET /v1/account":         s.account,
		"DELETE /v1/account":      s.deleteAccount,
		"PUT /v1/devices/self":    s.renameSelf,
		"DELETE /v1/devices/{fp}": s.removeDevice,
	} {
		mux.HandleFunc(pattern, func(w http.ResponseWriter, r *http.Request) {
			sum := sha256.Sum256(r.TLS.PeerCertificates[0].Raw)
			fp := hex.EncodeToString(sum[:])
			r.Body = http.MaxBytesReader(w, r.Body, s.lim.maxBody)
			err := s.st.seen(r.Context(), fp)
			if err == nil {
				err = serve(w, r, fp)
			}
			if err != nil {
				s.refuse(w, err)
			}
		})
	}
	return mux
}

var (
	errRequest = errors.New("bad-request")
	errRate    = errors.New("too-many-logins")
)

func (s *server) refuse(w http.ResponseWriter, err error) {
	for known, status := range map[error]int{
		errRequest:   http.StatusBadRequest,
		errNoAccount: http.StatusNotFound,
		errNoDevice:  http.StatusNotFound,
		errNoLogin:   http.StatusNotFound,
		errBound:     http.StatusConflict,
		errRate:      http.StatusTooManyRequests,
		errBusy:      http.StatusServiceUnavailable,
	} {
		if errors.Is(err, known) {
			answer(w, status, map[string]string{"error": known.Error()})
			return
		}
	}
	s.log.Error("failed", "reason", "storage")
	answer(w, http.StatusInternalServerError, map[string]string{"error": "internal"})
}

func answer(w http.ResponseWriter, status int, body any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}

func decodeName(r *http.Request) (string, error) {
	var body struct {
		Name string `json:"name"`
	}
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	if dec.Decode(&body) != nil {
		return "", errRequest
	}
	if _, err := dec.Token(); !errors.Is(err, io.EOF) || !validName(body.Name) {
		return "", errRequest
	}
	return body.Name, nil
}

func (s *server) startLogin(w http.ResponseWriter, r *http.Request, fp string) error {
	name, err := decodeName(r)
	if err != nil {
		return err
	}
	if !s.logins.allow(source(r.RemoteAddr)) {
		return errRate
	}
	l := login{
		id: secret(), fp: fp, name: name, state: secret(), nonce: secret(), verifier: secret(),
		expires: s.st.now().Add(s.lim.loginTTL).Unix(),
	}
	if err := s.st.startLogin(r.Context(), l); err != nil {
		return err
	}
	s.log.Info("login-started", "peer", fp[:8])
	answer(w, http.StatusOK, map[string]string{"id": l.id, "url": s.origin + "/v1/login/" + l.id + "/go"})
	return nil
}

func (s *server) loginStatus(w http.ResponseWriter, r *http.Request, fp string) error {
	result, reason, err := s.st.loginStatus(r.Context(), r.PathValue("id"), fp)
	if err != nil {
		return err
	}
	body := map[string]string{"status": result}
	if reason != "" {
		body["reason"] = reason
	}
	answer(w, http.StatusOK, body)
	return nil
}

func (s *server) account(w http.ResponseWriter, r *http.Request, fp string) error {
	devices, err := s.st.devices(r.Context(), fp)
	if err != nil {
		return err
	}
	answer(w, http.StatusOK, struct {
		Devices []device  `json:"devices"`
		Relay   relayInfo `json:"relay"`
	}{devices, s.relay})
	return nil
}

func (s *server) renameSelf(w http.ResponseWriter, r *http.Request, fp string) error {
	name, err := decodeName(r)
	if err != nil {
		return err
	}
	if err := s.st.rename(r.Context(), fp, name); err != nil {
		return err
	}
	w.WriteHeader(http.StatusNoContent)
	return nil
}

func (s *server) removeDevice(w http.ResponseWriter, r *http.Request, fp string) error {
	target := r.PathValue("fp")
	if !validFP(target) {
		return errRequest
	}
	if err := s.st.removeDevice(r.Context(), fp, target); err != nil {
		return err
	}
	s.log.Info("device-removed", "peer", target[:8])
	s.publish()
	w.WriteHeader(http.StatusNoContent)
	return nil
}

func (s *server) deleteAccount(w http.ResponseWriter, r *http.Request, fp string) error {
	if err := s.st.deleteAccount(r.Context(), fp); err != nil {
		return err
	}
	s.log.Info("account-deleted", "peer", fp[:8])
	s.publish()
	w.WriteHeader(http.StatusNoContent)
	return nil
}

func (s *server) publish() {
	if err := s.feed.write(context.Background(), s.st); err != nil {
		s.log.Error("failed", "reason", "allow-file")
	}
}
