mod decode;
mod luma;

use pms_decoder::Symbology;

/// The decoder's name for a testkit symbology.
pub fn symbology(s: pms_testkit::Symbology) -> Symbology {
    match s {
        pms_testkit::Symbology::Ean13 => Symbology::Ean13,
        pms_testkit::Symbology::Ean8 => Symbology::Ean8,
        pms_testkit::Symbology::UpcA => Symbology::UpcA,
        pms_testkit::Symbology::UpcE => Symbology::UpcE,
    }
}
