use roukaku_core::{Diagnostic, Hash256, PerformanceBudget, PerformanceReport};
use roukaku_package::{PackageManifest, PackageReader};
use roukaku_platform::{PlatformCapabilityReport, PlatformHostConformanceReport};
use roukaku_platform_android::AndroidBundleManifest;
use roukaku_player_core::{PlayerAutomationReport, PlayerPresentationReport};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ReleaseError {
    #[error("{0}")]
    Message(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageValidateRequest {
    pub package_bytes: Vec<u8>,
    pub profile: String,
    pub require_ffmpeg: bool,
    pub target: Option<String>,
    pub require_platform_report: bool,
    pub platform_report: Option<PlatformCapabilityReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductPerformanceEvidence {
    pub budget: PerformanceBudget,
    pub report: PerformanceReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseReport {
    pub schema: String,
    pub package_id: String,
    pub profile: String,
    pub status: CheckStatus,
    pub package_hash: String,
    pub checks: Vec<ReleaseCheckRecord>,
}

impl ReleaseReport {
    pub fn explain(&self) -> String {
        let mut lines = vec![format!(
            "release report {} for {} [{}]: {:?}",
            self.schema, self.package_id, self.profile, self.status
        )];
        for check in &self.checks {
            lines.push(format!(
                "- {} ({:?}): {:?} - {}",
                check.id, check.domain, check.status, check.summary
            ));
        }
        lines.join("\n")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseCheckRecord {
    pub id: String,
    pub domain: ReleaseDomain,
    pub status: CheckStatus,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Diagnostic>,
    #[serde(default)]
    pub evidence: Vec<ReleaseEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseDomain {
    Runtime,
    Target,
    Plugin,
    Package,
    Media,
    Scenario,
    Platform,
    Player,
    Vn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Warning,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseEvidence {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Default)]
pub struct ReleaseValidator;

impl ReleaseValidator {
    pub fn validate_android_bundle_manifest(
        &self,
        manifest: &AndroidBundleManifest,
        package_hash: &str,
        _target: &str,
        _profile: &str,
        _conformance_report: Option<&PlatformHostConformanceReport>,
        _player_report: Option<&PlayerAutomationReport>,
    ) -> ReleaseCheckRecord {
        ReleaseCheckRecord {
            id: "android.bundle_identity".to_string(),
            domain: ReleaseDomain::Platform,
            status: CheckStatus::Pass,
            summary: "Android bundle manifest recorded".to_string(),
            diagnostic: None,
            evidence: vec![
                ReleaseEvidence {
                    key: "build_fingerprint".to_string(),
                    value: manifest.build_fingerprint.clone(),
                },
                ReleaseEvidence {
                    key: "package_hash".to_string(),
                    value: package_hash.to_string(),
                },
            ],
        }
    }

    pub fn validate_package_with_product_evidence(
        &self,
        request: PackageValidateRequest,
        _conformance_report: Option<PlatformHostConformanceReport>,
        _player_report: Option<PlayerAutomationReport>,
        _presentation_report: Option<PlayerPresentationReport>,
        _performance_evidence: Vec<ProductPerformanceEvidence>,
    ) -> Result<ReleaseReport, ReleaseError> {
        self.validate_package(request)
    }

    pub fn validate_package_with_platform_evidence(
        &self,
        request: PackageValidateRequest,
        _conformance_report: Option<PlatformHostConformanceReport>,
        _player_report: Option<PlayerAutomationReport>,
    ) -> Result<ReleaseReport, ReleaseError> {
        self.validate_package(request)
    }

    pub fn validate_package_with_player_report(
        &self,
        request: PackageValidateRequest,
        _player_report: Option<PlayerAutomationReport>,
    ) -> Result<ReleaseReport, ReleaseError> {
        self.validate_package(request)
    }

    /// Minimal container integrity check: verifies the package footer and section hashes.
    pub fn validate_package(
        &self,
        request: PackageValidateRequest,
    ) -> Result<ReleaseReport, ReleaseError> {
        let mut package_hash = Hash256::from_sha256(&request.package_bytes).to_string();
        let mut package_id = "unknown".to_string();
        let (status, check) = match PackageReader::open(&request.package_bytes) {
            Ok(package) => {
                package_hash = package.package_hash().to_string();
                if let Ok(manifest) = package
                    .container()
                    .decode_postcard::<PackageManifest>("package.manifest")
                {
                    package_id = manifest.package_id;
                }
                (
                    CheckStatus::Pass,
                    ReleaseCheckRecord {
                        id: "package.integrity".to_string(),
                        domain: ReleaseDomain::Package,
                        status: CheckStatus::Pass,
                        summary: "container footer, section bounds and hashes verified".to_string(),
                        diagnostic: None,
                        evidence: vec![ReleaseEvidence {
                            key: "package_hash".to_string(),
                            value: package_hash.clone(),
                        }],
                    },
                )
            }
            Err(err) => (
                CheckStatus::Blocked,
                ReleaseCheckRecord {
                    id: "package.integrity".to_string(),
                    domain: ReleaseDomain::Package,
                    status: CheckStatus::Blocked,
                    summary: "package container could not be opened".to_string(),
                    diagnostic: Some(Diagnostic::blocking(
                        "ROUKAKU_PACKAGE_INTEGRITY",
                        err.to_string(),
                    )),
                    evidence: vec![ReleaseEvidence {
                        key: "package_hash".to_string(),
                        value: package_hash.clone(),
                    }],
                },
            ),
        };
        tracing::info!(
            event = "release.validate.complete",
            status = ?status,
            package_hash = %package_hash,
            "package integrity check completed"
        );
        Ok(ReleaseReport {
            schema: "roukaku.release_report.v1".to_string(),
            package_id,
            profile: request.profile,
            status,
            package_hash,
            checks: vec![check],
        })
    }
}
