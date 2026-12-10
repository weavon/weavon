//! URI schemes accepted by <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
//!
//! The 268 schemes come from black-box autolink probes of Pandoc.
//! Every scheme except `gemini` is also in the 267-scheme list of
//! `commonmark-extensions` 0.2.7.3 (`RebaseRelativePaths.hs`).
//!
//! The file also holds the URL tests [`is_scheme_url`] and [`is_non_local_url`].

use super::packed::{Span, text};

/// Returns `true` when `scheme` is a known URI scheme.
///
/// Matches ASCII letters without regard to case.
pub fn is_uri_scheme(scheme: &str) -> bool {
    SCHEMES
        .binary_search_by(|&span| {
            text(SCHEME_TEXT, span)
                .bytes()
                .cmp(scheme.bytes().map(|b| b.to_ascii_lowercase()))
        })
        .is_ok()
}

/// Returns `true` when `url`, with its outer white space trimmed, does not name
/// a local file. Examples are an empty URL, a fragment (`#a`), a network path
/// (`//host`), and a URL that starts with a scheme of two or more characters
/// and a colon (`http:`, `mailto:`).
pub fn is_non_local_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return true;
    }
    trimmed.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}

/// Returns `true` for a URL with a scheme of two or more characters and `://`,
/// for example `https://x.test/a.csl`.
pub fn is_scheme_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// The text of `SCHEMES`.
const SCHEME_TEXT: &str = concat!(
    "ms-secondary-screen-controllerms-settings-connectabledevicesms-settings-displays-topolog",
    "yms-settings-emailandaccountsms-settings-nfctransactionsms-settings-screenrotationms-sec",
    "ondary-screen-setupms-settings-notificationsms-settings-airplanemodems-settings-cloudsto",
    "ragecom-eventbrite-attendeems-settings-bluetoothms-settings-proximityms-settings-workpla",
    "cems-browser-extensionms-settings-cellularms-settings-languagems-settings-locationms-set",
    "tings-privacydlna-playcontainerms-gamebarservicesms-media-stream-idms-settings-camerams-",
    "virtualtouchpadms-settings-powerms-whiteboard-cmdchrome-extensionms-search-repairms-sett",
    "ings-lockms-settings-wifidlna-playsingleopaquelocktokenms-enrollmentms-powerpointms-stto",
    "verlayms-transit-togizmoprojectms-getofficems-officeappms-publisherxmlrpc.beepsms-drive-",
    "toms-infopathonenote-cmdthismessageview-sourcexcon-useridattachmentbrowserextfilesystemj",
    "avascriptmailserverms-projectms-walk-tosecondlifesoap.beepsadiumxtrafeedreadyhydrazoneir",
    "is.beepiris.xpcsms-accesspaparazziteamspeakfacetimeiotdiscoiris.lwzisostorems-excelms-vi",
    "sioplatformprosperoresourceteliaeidventrilovideotexappdatabesharebitcoincontentexampleke",
    "yparcmongodbms-helpms-wordmupdatesessionspotifyv-eventwyciwygz39.50rz39.50sbarioncalltof",
    "ingergeminigopherjabberlastfmmagnetmailtomarketms-spdmumblepkcs11redissreloadsoldatsubmi",
    "ttelnetthingstn3270unrealut2004webcalaboutcoapsgraphgtalkhttpshxxpsldapsmsnimmsrpsnotesp",
    "roxyqueryrsyncrtmfprtspsrtspushttpsieveskypesnewssteamstunsturnsvemmixfireymsgraaasacapa",
    "cctblobbolocriddictdntped2kfishh323icapiconimapippsirc6ircsisbnitmslvltmapsmtqpnntppackp",
    "almpmidprespsycpwidrtmpsftpsipssmtpsnmptftptoolwaiswpidwtaixmppacrafpafsaimaptcidcvsdavd",
    "nsdoidtndvbfaxgeogithamhcpiaxipnjarjmsmozmvnnfsnihocfpoprmisgnsmbsshsvntagtipudpvncxriaw",
    "ggqbtv",
);

/// The known URI schemes, sorted in byte order, as spans of `SCHEME_TEXT`.
static SCHEMES: [Span; 268] = [
    (1487, 1490),
    (1487, 1491),
    (1357, 1362),
    (1491, 1495),
    (1495, 1499),
    (1647, 1650),
    (939, 948),
    (1650, 1653),
    (1653, 1656),
    (1656, 1659),
    (1107, 1114),
    (1659, 1662),
    (849, 859),
    (1758, 1760),
    (1219, 1225),
    (1114, 1121),
    (1121, 1128),
    (1499, 1503),
    (1503, 1507),
    (859, 869),
    (1225, 1231),
    (1492, 1495),
    (577, 583),
    (577, 593),
    (1662, 1665),
    (1362, 1366),
    (1362, 1367),
    (268, 291),
    (1128, 1135),
    (1507, 1511),
    (1665, 1668),
    (1110, 1114),
    (1668, 1671),
    (1511, 1515),
    (72, 75),
    (453, 471),
    (641, 656),
    (1671, 1674),
    (1515, 1519),
    (1674, 1677),
    (1677, 1680),
    (1680, 1683),
    (1519, 1523),
    (1135, 1142),
    (1011, 1019),
    (1683, 1686),
    (948, 952),
    (948, 957),
    (869, 873),
    (869, 879),
    (1231, 1237),
    (1523, 1527),
    (1608, 1611),
    (1237, 1243),
    (1686, 1689),
    (1760, 1762),
    (1689, 1692),
    (723, 735),
    (1152, 1154),
    (1243, 1249),
    (1367, 1372),
    (1372, 1377),
    (1527, 1531),
    (1692, 1695),
    (1695, 1698),
    (1377, 1381),
    (1377, 1382),
    (1382, 1386),
    (1382, 1387),
    (957, 966),
    (1698, 1701),
    (1531, 1535),
    (1535, 1539),
    (328, 330),
    (1539, 1543),
    (797, 801),
    (1019, 1027),
    (1701, 1704),
    (1543, 1546),
    (1543, 1547),
    (1547, 1550),
    (1547, 1551),
    (1551, 1555),
    (966, 970),
    (966, 975),
    (1027, 1035),
    (975, 983),
    (975, 984),
    (1555, 1559),
    (1035, 1043),
    (1559, 1563),
    (1249, 1255),
    (1704, 1707),
    (879, 889),
    (1707, 1710),
    (1142, 1149),
    (1255, 1261),
    (1387, 1391),
    (1387, 1392),
    (1563, 1567),
    (1261, 1267),
    (889, 899),
    (1267, 1273),
    (1567, 1571),
    (1273, 1279),
    (820, 827),
    (1588, 1591),
    (1396, 1399),
    (240, 245),
    (1149, 1156),
    (1710, 1713),
    (984, 993),
    (354, 374),
    (783, 794),
    (671, 684),
    (1043, 1051),
    (471, 489),
    (735, 747),
    (1156, 1163),
    (794, 805),
    (489, 507),
    (747, 759),
    (684, 697),
    (899, 909),
    (759, 771),
    (593, 609),
    (0, 30),
    (170, 195),
    (30, 41),
    (220, 244),
    (291, 312),
    (507, 525),
    (374, 394),
    (244, 268),
    (30, 60),
    (60, 89),
    (89, 117),
    (394, 414),
    (414, 434),
    (609, 625),
    (117, 144),
    (195, 220),
    (543, 560),
    (434, 453),
    (312, 333),
    (144, 170),
    (625, 641),
    (333, 354),
    (1279, 1285),
    (697, 710),
    (710, 723),
    (525, 543),
    (1051, 1059),
    (909, 919),
    (560, 573),
    (560, 577),
    (1163, 1170),
    (1392, 1397),
    (1397, 1401),
    (1397, 1402),
    (1571, 1575),
    (1285, 1291),
    (1170, 1177),
    (1713, 1716),
    (1453, 1457),
    (1716, 1719),
    (1241, 1243),
    (1719, 1722),
    (1575, 1579),
    (1402, 1407),
    (1722, 1725),
    (1675, 1678),
    (805, 812),
    (805, 816),
    (656, 671),
    (1579, 1583),
    (1583, 1587),
    (993, 1002),
    (1291, 1297),
    (1059, 1067),
    (1587, 1591),
    (1725, 1728),
    (1591, 1595),
    (1067, 1075),
    (1407, 1412),
    (1595, 1599),
    (1599, 1603),
    (1762, 1764),
    (1412, 1417),
    (1297, 1302),
    (1297, 1303),
    (1303, 1309),
    (1075, 1078),
    (1075, 1083),
    (1728, 1731),
    (1417, 1422),
    (1422, 1427),
    (1603, 1607),
    (1427, 1431),
    (1427, 1432),
    (1432, 1437),
    (919, 929),
    (481, 488),
    (1177, 1184),
    (1607, 1611),
    (1731, 1734),
    (1437, 1442),
    (1442, 1447),
    (1611, 1614),
    (1611, 1615),
    (1447, 1452),
    (1734, 1737),
    (59, 62),
    (1615, 1619),
    (1452, 1457),
    (1619, 1623),
    (929, 938),
    (929, 939),
    (1309, 1315),
    (1184, 1191),
    (1737, 1740),
    (1457, 1462),
    (1462, 1466),
    (1462, 1467),
    (1315, 1321),
    (1740, 1743),
    (1743, 1746),
    (1002, 1011),
    (1083, 1086),
    (1083, 1091),
    (1321, 1327),
    (1623, 1627),
    (1327, 1333),
    (816, 827),
    (1746, 1749),
    (1333, 1339),
    (1627, 1631),
    (1467, 1471),
    (1467, 1472),
    (1764, 1766),
    (1749, 1752),
    (1339, 1345),
    (1468, 1471),
    (1345, 1351),
    (1191, 1198),
    (1472, 1477),
    (1091, 1099),
    (1099, 1107),
    (827, 838),
    (1752, 1755),
    (1631, 1635),
    (1351, 1357),
    (1635, 1639),
    (360, 362),
    (1455, 1458),
    (1639, 1643),
    (1198, 1205),
    (838, 842),
    (838, 849),
    (1477, 1482),
    (771, 782),
    (771, 783),
    (1643, 1647),
    (1755, 1758),
    (1482, 1487),
    (1205, 1211),
    (1205, 1212),
    (1212, 1219),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::packed::{assert_valid, fingerprint};

    #[test]
    fn schemes_table_matches_pre_pack_fingerprint() {
        assert_valid(SCHEME_TEXT, SCHEMES);
        assert!(
            SCHEMES
                .windows(2)
                .all(|pair| text(SCHEME_TEXT, pair[0]) < text(SCHEME_TEXT, pair[1]))
        );
        assert_eq!(
            fingerprint(SCHEMES.iter().map(|&span| text(SCHEME_TEXT, span))),
            0xd647_64ff_0367_787f
        );
        assert_eq!(
            fingerprint(
                SCHEMES
                    .iter()
                    .map(|&span| text(SCHEME_TEXT, span))
                    .filter(|&s| s != "gemini")
            ),
            0x8841_da25_ecb8_6cef
        );
        for &span in &SCHEMES {
            let scheme = text(SCHEME_TEXT, span);
            assert!(is_uri_scheme(scheme), "{scheme}");
            assert!(is_uri_scheme(&scheme.to_ascii_uppercase()), "{scheme}");
        }
        for miss in ["", "foo", "http:", "gemini2", "zzz"] {
            assert!(!is_uri_scheme(miss), "{miss}");
        }
    }
}
