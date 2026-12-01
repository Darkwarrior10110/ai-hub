use crate::installer::security::{SignatureVerificationResult, SignatureVerifier};
use std::path::Path;

#[derive(Debug, Default)]
pub struct WindowsAuthenticodeVerifier;

impl WindowsAuthenticodeVerifier {
    pub fn new() -> Self {
        Self
    }
}

impl SignatureVerifier for WindowsAuthenticodeVerifier {
    fn verify(&self, path: &Path) -> SignatureVerificationResult {
        if !path.exists() {
            return SignatureVerificationResult::Unavailable("File does not exist".to_string());
        }

        #[cfg(windows)]
        {
            let path_str = path.to_string_lossy().to_string();
            // Use PowerShell to query Get-AuthenticodeSignature safely without shell injection
            let script = format!(
                "try {{ $sig = Get-AuthenticodeSignature -LiteralPath '{}'; [PSCustomObject]@{{ Status = [int]$sig.Status; StatusStr = [string]$sig.Status; Message = [string]$sig.StatusMessage; Subject = [string]$sig.SignerCertificate.Subject }} | ConvertTo-Json -Compress }} catch {{ '{{\"Status\":-1,\"StatusStr\":\"Error\",\"Message\":\"' + $_.Exception.Message + '\",\"Subject\":\"\"}}' }}",
                path_str.replace('\'', "''")
            );

            let output = std::process::Command::new("powershell.exe")
                .arg("-NoProfile")
                .arg("-NonInteractive")
                .arg("-Command")
                .arg(&script)
                .output();

            match output {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if stdout.is_empty() {
                        return SignatureVerificationResult::Unavailable(
                            "PowerShell Authenticode returned empty output".to_string(),
                        );
                    }

                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&stdout) {
                        let status = json["Status"].as_i64().unwrap_or(-1);
                        let status_str = json["StatusStr"].as_str().unwrap_or("");
                        let msg = json["Message"].as_str().unwrap_or("").to_string();
                        let subject = json["Subject"].as_str().unwrap_or("").to_string();

                        match (status, status_str) {
                            (0, _) | (_, "Valid") => SignatureVerificationResult::Valid {
                                publisher: if subject.is_empty() {
                                    "Trusted Publisher".to_string()
                                } else {
                                    subject
                                },
                                details: msg,
                            },
                            (2, _) | (_, "NotSigned") => SignatureVerificationResult::NotSigned,
                            (3, _) | (_, "HashMismatch") => {
                                SignatureVerificationResult::UntrustedOrSelfSigned {
                                    publisher: if subject.is_empty() {
                                        None
                                    } else {
                                        Some(subject)
                                    },
                                    reason: format!(
                                        "File hash mismatch (binary tampered or corrupted): {msg}"
                                    ),
                                }
                            }
                            (4, _) | (_, "NotTrusted") => {
                                SignatureVerificationResult::UntrustedOrSelfSigned {
                                    publisher: if subject.is_empty() {
                                        None
                                    } else {
                                        Some(subject)
                                    },
                                    reason: if msg.is_empty() {
                                        "Untrusted certificate authority or self-signed signature"
                                            .to_string()
                                    } else {
                                        msg
                                    },
                                }
                            }
                            _ => SignatureVerificationResult::UntrustedOrSelfSigned {
                                publisher: if subject.is_empty() {
                                    None
                                } else {
                                    Some(subject)
                                },
                                reason: format!(
                                    "Signature status '{status_str}' (code {status}): {msg}"
                                ),
                            },
                        }
                    } else {
                        SignatureVerificationResult::Unavailable(format!(
                            "Failed to parse Authenticode JSON response: {stdout}"
                        ))
                    }
                }
                Err(e) => SignatureVerificationResult::Unavailable(format!(
                    "Failed to launch PowerShell for Authenticode check: {e}"
                )),
            }
        }

        #[cfg(not(windows))]
        {
            SignatureVerificationResult::Unavailable(
                "Windows Authenticode verification is only available on Windows".to_string(),
            )
        }
    }
}
