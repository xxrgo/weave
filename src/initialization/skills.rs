//! Optional project skills. Only an explicit install can refresh an exact,
//! known prior release. No symlink traversal, global config or trust changes.
use crate::workspace;
use anyhow::{Result, ensure};
use std::{
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const TASK: &str = include_str!("../../skills/weave-task/SKILL.md");
pub const CHECKS: &str = include_str!("../../docs/decisions.md");
const GUIDES: &[(&str, &str)] = &[
    ("weave-init", super::GUIDE),
    ("weave-task", TASK),
    (
        "weave-reframe",
        include_str!("../../skills/weave-reframe/SKILL.md"),
    ),
    (
        "weave-invent",
        include_str!("../../skills/weave-invent/SKILL.md"),
    ),
    (
        "weave-systems",
        include_str!("../../skills/weave-systems/SKILL.md"),
    ),
    (
        "weave-unblock",
        include_str!("../../skills/weave-unblock/SKILL.md"),
    ),
    (
        "weave-further",
        include_str!("../../skills/weave-further/SKILL.md"),
    ),
];

pub(crate) fn guide(topic: &str) -> Option<&'static str> {
    GUIDES
        .iter()
        .find_map(|&(name, body)| (name.strip_prefix("weave-") == Some(topic)).then_some(body))
}

const LICENSE: &str = include_str!("../../LICENSE");

fn folder(root: &Path, segments: &[&str], create: bool) -> Result<Option<PathBuf>> {
    let mut dir = root.to_owned();
    for segment in segments {
        dir.push(segment);
        match dir.symlink_metadata() {
            Ok(meta) => ensure!(
                meta.is_dir() && !workspace::link(&meta),
                "unsafe project skill directory"
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                fs::create_dir(&dir)?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(dir))
}

struct SkillFile {
    name: &'static str,
    filename: &'static str,
    body: &'static str,
    previous: Option<blake3::Hash>,
}

// Prior local distributions, LF and CRLF. Unknown bytes, including a
// one-character edit, must never be replaced by the installer.
fn previous_release(name: &str, filename: &str, hash: blake3::Hash) -> bool {
    let key = match filename {
        "SKILL.md" => name,
        "LICENSE" => "LICENSE",
        _ => return false,
    };
    let allowed: &[&str] = match key {
        // 52-r4 shipped the same license for all seven skills, LF and CRLF.
        "LICENSE" => &[
            "977cbc11d5737a032503a6d3a07023a6b415ecf6ca94852049cec2b58e91ee92",
            "a60b2228b9f6f4d6e485e52f062a7a8e5979976ef24bce7fec73f1e820acbb62",
        ],
        "weave-init" => &[
            // 52-r4, LF and CRLF.
            "86761338be525556ad09693e8bbf824f8563affcac22f723ba71373de92e1c15",
            "96cb5ce8d041fcb452ca052356c8cabd421dfa9888533247c62f8dfaff80df3e",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "c66b8ed589040fc6ca42163fa08cb2fb932947d10f7dc527f57032b9953ba372",
            "48db60744839bc773eaf80f901052eadfac79609935224fd1f6c71c16c2a63a1",
            // 49-r2 through 51-r1, before linked worktree guidance, LF and CRLF.
            "14d185866c3859ff0277ee46ece9515f52abbda9449afcbec4b57e818ae2f415",
            "c8186d3ba6aa4864f05fd367c6cb12eb99c9935e123ca267b162a786bdae25c9",
            // 49-r1, before account reviews in chat, LF and CRLF.
            "016749798169ad319e4ea6634e574bfc1cb8266e0a5969006aa9c818b2662816",
            "c21594f4bca4b6269a03958209a88265e6047657b40e8d657cf1f1ee39f20708",
            // Before versioned update and migration prompts, LF and CRLF.
            "046c17c7aa43f6a7422ef0b87c4749943734d8ceee0afdd5d73472a39e91a1f5",
            "67b7ab65fb11f4552ac51fbfdc3439b6f945811b8842d1de42a4f09dd67ae115",
            // Before enforced notebook approval, LF and CRLF.
            "c5cdb6f206b3cbfac3ed68b70b4c11b465f1782f0c85d00058533ccbf304724c",
            "956329eb7a215deb2ee4101a5157d05d6ad2942b71b9684e41f986df09779dd8",
            // Earlier seven-skill bundle, LF and CRLF.
            "f337b4189698857f5f52511214658a4053d9d5b07234b7c5bd8c8b4bbe6f52f5",
            "9c3004f6f0d2b9b0e75b1da0587260a7c554b2e5b08a8cdd599964dea06cd2f9",
            // First local skills bundle, LF and CRLF.
            "d6f1abfa15795beae0424d1b4a48efaedb36502b9dec421ab6e92025d3a805a6",
            "cb8190ad73ad15c31f37a031b0188f0e4a2eca07ed02dffe2ec1b0f43c61e54d",
            // Shipped 44, LF and CRLF.
            "f26ebf1fe99373bc019c77e2a2241e0033b4194408f35082d92401da2d2794f2",
            "5fad4e343c38ba0ef9db3ce7f4810efc2ea58ce56885756904f6d070a2094ee4",
            "93f0cdc2cc36e76c9b18f234b601822ebf6fa4df5c1e508be16ca8a4e1100ab6",
            "e54f5e74cab16124f83006fa8a00fea3abbb1ac4a1de10fec4d5709c31e0e9c4",
            "f63a9c05a5dd60c6b8e4ca920d137de5c054ee3e041839445a98588dde694caf",
            "d339f82c5997186b4c60673abffe4b8d9ab743493ee72b31ad941981dbe6cae9",
            "749f6d1e09dc679e5ce7ff0bfd016000db484352abb7d0c0c4ec63dc06ac4c52",
            "3bf43ce2987c9be5692b04577aa78a3caf7f35d0656701f342c2757bfcc826d2",
            "62655742ac69b8f813b98a12813c764da3fdbafea0fc1a2b66c7fcc9b503469c",
            "7008947856c86916ac7e13817ef92bb8b1f45356a00b74cdf1407a83ae103df8",
            "e741b657c7d33b7c2128ab984e12fff059a8e0e1d026f7460ace069709f96816",
            "a3c1b179d8e80e19d7a3b18231068caa110e4c58e4b97d9811da3673c4700f6a",
            "d399c5d8da810d6b3a162646528a7c81635c7765837c635bff770c8301cc5a0d",
            "520aa735748503bce0c0132a66f22286e0b06273adebddbc5a454badaeac0909",
        ],
        "weave-task" => &[
            // 52-r4, LF and CRLF.
            "e72d2f8ce0a429cb4714a54104f91e5c1399bbbb3d12fbe26ddf71c657380454",
            "135a429a4baf606e61982c86ecf5dcc0469389e29fe4a5171671f176a0688c29",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "a8ce79a6ef702ba12f6737c1b65bb4699023ddbb07c6d4fdd06da36ca7640976",
            "a5398c0dee8abcf53cc4c6731a05ea84a9c35cd19e425755b70f91339ec1c204",
            // 49-r1, before account reviews in chat, LF and CRLF.
            "46f0ce94d49e66f17b1a71f64f332872ca4bab25b01410bed7eb51d35d3763df",
            "c61879c40929461f1de9c5ff451e68282086cb8098cfa2e692ff62810df0fab0",
            // Before enforced notebook approval, LF and CRLF.
            "c4267ec6cfc8a775f48229f18db1dbe4ecc3f33b96a08fb7dd6a6dd13826818a",
            "ad8e28473ba180d90b3ac04a45b50210955613b761c6c80d527258caa8f4b731",
            // First guide with project memory, LF and CRLF.
            "202a753469d72ad05b0a29520bd57d57de9a78983c3c63e253af3787ac4f2b17",
            "816d3d04cd781d27161b78d63b14bfa1f55a381242d390a57dd298d3cf849c66",
            // Earlier seven-skill bundle, LF and CRLF.
            "c1a323362ba3249c1d70d119d405eb887a0feac6cf695d4fd99f5127b8bc33df",
            "396b7608ee74be0745766eac64f87ebfe30128dbe07f832b3a8ecd28c8a69e27",
            // First local skills bundle, LF and CRLF.
            "d7c26c4c34a3b0903e43fc259c32678bf49fe5a1191293737668cd8fc45ae97c",
            "f3facb4165ba11d2f83fcbb674f0d76afff8c1c739b7d99f90200b1230432f7d",
            // Shipped 44, LF and CRLF.
            "77682b11c2a98ab9e7c1dfa76123aaafbe9cf1a9a05ebdbade62eddaef465073",
            "c7f4577e09fff9e38b4a155ed8bc92398bc1caefee118b77113c4c6b5c3d3eae",
            "89f53b6e144976c210f7fae019918e64b43bd4270ed2b93032d01936c674f458",
            "19797ac674e5678f73e90a31b2939796cdf322826359528e35b10033718dbba4",
            "f7fd72fdb279cc195e7cc022ff1d28f3004ecbc44805a402a7f99f37b92ce382",
            "9b1e60291c0a554c0da2a6f98124b12dd10cc71cd17241761e7d5f468a674d64",
            "b5969251c4d4137a98e22f897483c57f8e3152e70d68963d1294c715b348048a",
            "fc96c2cbfb319b4fea45e2ce640188020abbd90c2bdf7e6d37e9b17fb4940c33",
            "b242c686ce34c5fe685b33fa7070c1d384f7ca597d4e10b10d9083e7671fed75",
            "699947030052b7e7de8fed2239269d2c10bf4b2cdc029508c4ee790dbc6dc84b",
            "57cbad448967f3107c33a0091616d44b5569d24091c77d78a1a46a4da9c39ed7",
            "3efb5f385622e4f637370e15358648618fe4e7ae36b1f1d0e756c7b8aa54228f",
            "4ff60fedeaba1f550dc64ee5bad8c77b2a2a8f2f42995b5681807995f2e1c8a5",
            "f61ecb327017bdaa06e1d7c031c6682740224e799f61a5b7c829169912a117c8",
            "a776c80042088abbc218a40b70a60238f98601b05961eae292f2008a0ff6f6ba",
            "886a5a05792ddd383eae3a139ea977f9e575947ae6ec4d1d5e75e16f46e5b016",
            "d83ae5e28dd374fc19c8d234b9159df3bcedfda09894717a5fceb7dc82f67c5e",
            "2f39bb6ab4e504f3f5c9f421e572ad25ce5b5fb6995e0aa0a26717be1c515b12",
            "25fa8177aabbfece0cc79e09a4826e242d54fd2cba6ffa38745a55f26b32f12d",
            "884ab4b1bbdd71a07e5987ef7d846881813fc3f29fd5fcdb654b0a1a8d9247f9",
            "69f3668bf0f9f47029364441eccab98d39c1bf43050f7e906fb2d9cacb3e77c0",
            "000084d295917396055494645b0cfe188163886c9f07c0d18c326d12ed1671c9",
            "b148354d8249f873e1d5af0a1f56783a4dc5c56f20d0cd01357150c91e25e3a6",
            "9c641d9d9f44d7b95dd5184ccb3de92be278f2b2fe5ecc7f21321a3fa9f83a63",
            "c5101d301452e4dab972b820118623dcebbbdaa4fcbc96e03c4d9b0bbda2aae4",
            "481afebc4135ee47f07c8e81fb0d9393120622d234d7f9022ab95c7a50282de3",
            "713c75c84cb6caf7296796cc8eec281a09c10e61d48ebda576715db0ec8afd19",
            "d6da5c5f7bcd285f08dfbe666cf7bc398775553ea91c80cd68619d038a47e4f7",
            "b05209844d7381cfd251b7f5b49a4617a78e446fdda8e3b65bb93a5a14c22682",
            "9cbac2d624043a9560c705fcacc2bdb30dc2116f880ee56bcd76d3b638985a64",
            "7833577fb9f1093b47ad0125683e116c20b71f3a687f5d53229f0c1d7eb27cec",
            "9934957fc5bc9997f403974335c63853a94e87a2b90a6774183656f658b8956d",
            "faefeba4888dd65388cb783f0d885018a44bf5edaed727ece534f8d096146aa0",
            "6d1fe3fc39c4d5a7a1430c7964165c90106e28f55a03a7f7dc00e3392a4739ab",
            "320b97e87b11d0111bf44e3def09a21c3dbdad839cc0b5c05452c8283e595527",
            "a8dd680898a52bf1786e20d66fc8933d8410a9b1be0f61ef4e211c13e5ef9633",
            "f2792fa2e27780b73302cd8c390f55dca5288492e93c747179171dd3a94812fd",
            "0e432fed091e9d518c2f6ef28c98b00f6e22f494dd9c251f1ce69cc83edfd92e",
        ],
        "weave-reframe" => &[
            // 52-r4, LF and CRLF.
            "591597c119e0b11ec44f184f33f7f5aed06de4aed200c972c661bc0049be930a",
            "5c70b8de374c812b79abd516d4b8777424c1aa20236d146cc01fabf4d5082e61",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "3bce0023437550f94ab879bce180127b7d1540f7b56e591fffb3debc9ef878e2",
            "9c653b6b3a0ef2083b17270ca1dc860758a24e0bd23e3ed725ce433950753f65",
            // First local skills bundle, LF and CRLF.
            "44e909e0c860423091baa976fef1d504c3bd234930c1211c133b788e297ba689",
            "0f035942d2f96168d3513283e90eacc247d20f9dec242971ab67b92b73fb4cb7",
        ],
        "weave-invent" => &[
            // 52-r4, LF and CRLF.
            "df656f0d1e03bcbc7e31bc0b37fb1f99815a5953bb6544c09d6ca0c627318865",
            "214cca8cae2b8b449b4706ad5f26d72808bf711e224887fd4f11cae1003d99c9",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "46aded19192b0dae3d640fbd7fce1d72b364491b9779ad767253e78b72df7668",
            "7ce8d5143f70fefd8a2b58da7224d794b2c128ee58df6d386a92ca2c595308d9",
            // First local skills bundle, LF and CRLF.
            "1ac6e74275445726438a42c00d25328e11fbd20089f3bc1de3c969367ed46205",
            "aa08229543aa9a7fec672b9509a3a61e58cbb326c3495121f8f805b709d93840",
        ],
        "weave-systems" => &[
            // 52-r4, LF and CRLF.
            "f9bc708ae8a7040075dc4a7537ece552eae2ea2060351a66798679336e32adb7",
            "ca23c29a1d2db2a40f044d745c096b81ff312e2718ac0851701ddc02e02fd9fb",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "31f2c9f4df7d96d533eee52c71889b8cfc321e47bf9ef8f094872618796846e2",
            "3780c1a09227255f7020485f53373a25f99378191a3b8e8e437f139b57992ae8",
            // First local skills bundle, LF and CRLF.
            "56d191d649038eaacf0869b0fd02c4942cf804ebfb4d6e5a66ced311ec816331",
            "15670899cc7a286ad02e03fab19a591d141d4abbc63c791edb30cf088b63f9c2",
        ],
        "weave-unblock" => &[
            // 52-r4, LF and CRLF.
            "a93860f032e823df473e9f3c8d1a5f0fe515260d5b918b1992fe0f58fbee6082",
            "95f89a1506c9d4d4ba5a3cd290e2f47b924562ebe4ee6cddf3ec4ba9c381909c",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "e3256bb7ea4edf5340f16d1b1e9cdf152d9ff0401e6237b3668c5a97aaed7f59",
            "bb240d85aaf6b2d1d39107d7f911bb7faaf9638a61c5651bfa5354f998a23e89",
            // First local skills bundle, LF and CRLF.
            "c66c774d6a9d40791703b5223b5881239eae55d913e35fbeb43ec394c0d0105f",
            "cadd595c486d6156e20b3bf559f176f53ea586d95cc75e4cbc40ed311572ebdd",
        ],
        "weave-further" => &[
            // 52-r4, LF and CRLF.
            "dc39fa3411cbee833fe0e9e88496b27c788a336bbe4ccbb377afc3248beca1a5",
            "8140554245aa5479ed01eed880439323b343ad42dbe7f01792d60182d9ca40d8",
            // 52-r3, before per-skill license metadata, LF and CRLF.
            "88bad130c6e2e629d29aa8637a466028a0e8b138c12454ac30a2110b0190a248",
            "6d2575fadcfa5d1b0900589199ef999cdcbbc40b1d64b48e0bdb866f969560f2",
            // Earlier seven-skill bundle, LF and CRLF.
            "6d954de29ffc0d525b0833dd4c0a864e217e647a41790249bf2f5bff76c35254",
            "7ff90585cf713c9b889bf3099ce9ac9626da3605f6e1c4e49f62c92e9482f9eb",
            // First local skills bundle, LF and CRLF.
            "52a2b56a35d155db48cdba01ae0791cf9e97c01b52edf35efa61198c09d71069",
            "9c148c0192a4c7cf494e9142564846129f1eb29d55404cb52afb68369156338e",
        ],
        _ => return false,
    };
    allowed.contains(&hash.to_hex().as_str())
}

fn missing(root: &Path) -> Result<Vec<SkillFile>> {
    let mut plan = vec![];
    for &(name, guide) in GUIDES {
        let dir = folder(root, &[".agents", "skills", name], false)?;
        for (filename, body) in [("LICENSE", LICENSE), ("SKILL.md", guide)] {
            let mut previous = None;
            if let Some(dir) = &dir {
                let file = dir.join(filename);
                if !file
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound)
                {
                    let existing = workspace::read_bounded(&file, 128 << 10)?;
                    // A checkout can convert the entire current guide to
                    // CRLF. Recognize that exact form without rewriting it.
                    // Mixed endings and any authored edit remain conflicts.
                    if existing == body.as_bytes()
                        || existing.contains(&b'\r')
                            && !body.contains('\r')
                            && existing == body.replace('\n', "\r\n").as_bytes()
                    {
                        continue;
                    }
                    let hash = blake3::hash(&existing);
                    ensure!(
                        previous_release(name, filename, hash),
                        "existing .agents/skills/{name}/{filename} differs, review before installing"
                    );
                    previous = Some(hash);
                }
            }
            plan.push(SkillFile {
                name,
                filename,
                body,
                previous,
            });
        }
    }
    Ok(plan)
}

pub fn status(root: &Path) -> &'static str {
    match missing(root) {
        Ok(items) if items.is_empty() => "installed",
        Ok(items) if items.iter().any(|s| s.previous.is_some()) => "update_available",
        Ok(items) if items.len() == GUIDES.len() * 2 => "not_installed",
        Ok(_) => "partial",
        Err(_) => "unmanaged",
    }
}

/// A project may have other skills with similar names. Enumerate names only.
/// Neither a prefix nor matching bytes at another path establish ownership.
#[derive(Default, serde::Serialize)]
pub(crate) struct Review {
    pub additional_entries: Vec<String>,
    pub incomplete: bool,
}

pub(crate) fn review(root: &Path) -> Review {
    let mut result = Review::default();
    let dir = match folder(root, &[".agents", "skills"], false) {
        Ok(Some(dir)) => dir,
        Ok(None) => return result,
        Err(_) => {
            result.incomplete = true;
            return result;
        }
    };
    let Ok(entries) = fs::read_dir(dir) else {
        result.incomplete = true;
        return result;
    };
    for (index, entry) in entries.enumerate() {
        if index >= 4096 {
            result.incomplete = true;
            break;
        }
        let Ok(entry) = entry else {
            result.incomplete = true;
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.to_ascii_lowercase().starts_with("weave-")
            || GUIDES.iter().any(|(known, _)| name == *known)
        {
            continue;
        }
        if name.len() > 80
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            result.incomplete = true;
            continue;
        }
        result
            .additional_entries
            .push(format!(".agents/skills/{name}"));
    }
    result.additional_entries.sort_unstable();
    result.incomplete |= result.additional_entries.len() > 32;
    result.additional_entries.truncate(32);
    result
}

fn plan(root: &Path) -> Result<Vec<SkillFile>> {
    for var in ["HOME", "USERPROFILE", "CODEX_HOME"] {
        if let Some(home) = env::var_os(var).and_then(|s| PathBuf::from(s).canonicalize().ok()) {
            ensure!(home != root, "project skills cannot target the user home");
        }
    }
    missing(root)
}

/// Reject known conflicts before setup publishes a new index. Re-read
/// everything at installation because the files may have changed meanwhile.
pub(crate) fn preflight(root: &Path) -> Result<()> {
    plan(root).map(drop)
}

pub fn install(root: &Path) -> Result<()> {
    for SkillFile {
        name,
        filename,
        body,
        previous,
    } in plan(root)?
    {
        let dir = folder(root, &[".agents", "skills", name], true)?
            .expect("requested directory creation");
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(body.as_bytes())?;
        tmp.as_file().sync_all()?;
        let file = dir.join(filename);
        if let Some(hash) = previous {
            ensure!(
                blake3::hash(&workspace::read_bounded(&file, 128 << 10)?) == hash,
                "project skill changed during setup"
            );
            tmp.persist(file).map_err(|e| e.error)?;
        } else {
            tmp.persist_noclobber(file).map_err(|e| e.error)?;
        }
    }
    Ok(())
}
