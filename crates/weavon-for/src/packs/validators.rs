use crate::pack::{DestinationPack, PackBacking, Source};

pub(super) const FACTUR_X: DestinationPack<'static> = DestinationPack {
    id: "factur-x",
    title: "Factur-X",
    sources: &[Source {
        title: "FNFE-MPE, Factur-X 1.10 and ZUGFeRD 2.6",
        url: "https://fnfe-mpe.org/factur-x/factur-x_en/",
        publication_date: Some("2026-12-08"),
        effective_date: Some("2027-01-04"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::UpstreamValidator {
        upstream_tool: "fnfe-mpe-factur-x",
        schema_uri: "https://fnfe-mpe.org/factur-x/factur-x_en/",
        edition: "1.10",
    },
};

pub(super) const XRECHNUNG: DestinationPack<'static> = DestinationPack {
    id: "xrechnung",
    title: "XRechnung",
    sources: &[
        Source {
            title: "KoSIT, XRechnung 3.0.2 versions and bundles",
            url: "https://xeinkauf.de/xrechnung/versionen-und-bundles/",
            publication_date: Some("2026-08-31"),
            effective_date: Some("2026-08-31"),
        },
        Source {
            title: "KoSIT, validator configuration for XRechnung, release 2026-08-31",
            url: "https://github.com/itplr-kosit/validator-configuration-xrechnung",
            publication_date: Some("2026-08-31"),
            effective_date: Some("2026-08-31"),
        },
    ],
    verified_date: "2026-12-25",
    backing: PackBacking::UpstreamValidator {
        upstream_tool: "kosit-validator",
        schema_uri: "https://github.com/itplr-kosit/validator-configuration-xrechnung",
        edition: "2026-08-31",
    },
};

pub(super) const PEPPOL_BIS3: DestinationPack<'static> = DestinationPack {
    id: "peppol-bis3",
    title: "Peppol BIS Billing 3.0",
    sources: &[Source {
        title: "OpenPEPPOL, BIS Billing 3.0, release 3.1.0",
        url: "https://github.com/OpenPEPPOL/peppol-bis-invoice-3",
        publication_date: Some("2026-12-02"),
        effective_date: Some("2026-12-02"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::UpstreamValidator {
        upstream_tool: "openpeppol-bis-billing",
        schema_uri: "https://github.com/OpenPEPPOL/peppol-bis-invoice-3",
        edition: "3.1.0",
    },
};

pub(super) const VERAPDF_PDFA: DestinationPack<'static> = DestinationPack {
    id: "verapdf-pdfa",
    title: "PDF/A",
    sources: &[Source {
        title: "veraPDF validation profiles, tag v1.30.4",
        url: "https://github.com/veraPDF/veraPDF-validation-profiles",
        publication_date: Some("2026-11-10"),
        effective_date: Some("2026-11-10"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::UpstreamValidator {
        upstream_tool: "verapdf",
        schema_uri: "https://github.com/veraPDF/veraPDF-validation-profiles",
        edition: "1.30.4",
    },
};

pub(super) const EPUBCHECK: DestinationPack<'static> = DestinationPack {
    id: "epubcheck",
    title: "EPUB",
    sources: &[Source {
        title: "W3C EPUBCheck, release 5.4.0",
        url: "https://github.com/w3c/epubcheck",
        publication_date: Some("2026-09-15"),
        effective_date: Some("2026-09-15"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::UpstreamValidator {
        upstream_tool: "epubcheck",
        schema_uri: "https://github.com/w3c/epubcheck",
        edition: "5.4.0",
    },
};
