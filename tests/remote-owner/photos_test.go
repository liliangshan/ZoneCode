package control

import "testing"

// D16 uses the same instrumented HTTP handler and mounted siblings as the controller race suite.
func TestZoneCodePhotoSiblings(t *testing.T) {
	zcEvidence(t, "passed", measurePhotoSiblings(t))
}
