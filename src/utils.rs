use serde::{Deserialize, Deserializer};

pub(crate) fn deserialize_pair_as_i32<'de, D>(deserializer: D) -> Result<(i32, i32), D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Num {
        Int(i32),
        Float(f32),
    }

    impl Num {
        fn into_i32(self) -> i32 {
            match self {
                Num::Int(v) => v,
                Num::Float(v) => v.round() as i32,
            }
        }
    }

    let (a, b) = <(Num, Num)>::deserialize(deserializer)?;
    Ok((a.into_i32(), b.into_i32()))
}
