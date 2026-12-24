//! Host-only tests (no SBF program) for how `Asset::from_bytes` and `Collection::from_bytes`
//! read the plugin registry, covering cases the program cannot produce.
#![cfg(not(feature = "anchor"))]

use borsh1::to_vec;
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1, PluginHeaderV1, PluginRegistryV1},
    types::{
        Creator, Edition, FreezeDelegate, Key, Plugin, PluginAuthority, PluginType, RegistryRecord,
        Royalties, RuleSet, UpdateAuthority,
    },
    Asset, BasePlugin, Collection,
};
use solana_program::pubkey::Pubkey;

/// Lays out `base | PluginHeaderV1 | plugins.. | PluginRegistryV1` the way the program does.
/// Returns the account data, the registry offset and the offset of each plugin.
fn account(base: Vec<u8>, plugins: &[(Plugin, PluginAuthority)]) -> (Vec<u8>, usize, Vec<u64>) {
    let header_offset = base.len();
    let mut data = base;
    data.resize(header_offset + PluginHeaderV1::LEN, 0);

    let mut registry = vec![];
    for (plugin, authority) in plugins {
        registry.push(RegistryRecord {
            plugin_type: PluginType::from(plugin),
            authority: authority.clone(),
            offset: data.len() as u64,
        });
        data.extend(to_vec(plugin).unwrap());
    }
    let offsets = registry.iter().map(|r| r.offset).collect();

    let registry_offset = data.len();
    let header = PluginHeaderV1 {
        key: Key::PluginHeaderV1,
        plugin_registry_offset: registry_offset as u64,
    };
    data[header_offset..header_offset + PluginHeaderV1::LEN]
        .copy_from_slice(&to_vec(&header).unwrap());
    data.extend(
        to_vec(&PluginRegistryV1 {
            key: Key::PluginRegistryV1,
            registry,
            external_registry: vec![],
        })
        .unwrap(),
    );
    (data, registry_offset, offsets)
}

fn asset_base() -> Vec<u8> {
    to_vec(&BaseAssetV1 {
        key: Key::AssetV1,
        owner: Pubkey::new_from_array([1; 32]),
        update_authority: UpdateAuthority::Address(Pubkey::new_from_array([2; 32])),
        name: "asset".to_string(),
        uri: "https://example.com/a".to_string(),
        seq: None,
    })
    .unwrap()
}

fn collection_base() -> Vec<u8> {
    to_vec(&BaseCollectionV1 {
        key: Key::CollectionV1,
        update_authority: Pubkey::new_from_array([3; 32]),
        name: "collection".to_string(),
        uri: "https://example.com/c".to_string(),
        num_minted: 7,
        current_size: 5,
    })
    .unwrap()
}

fn base_plugin(authority: PluginAuthority, offset: u64) -> BasePlugin {
    BasePlugin {
        authority: authority.into(),
        offset: Some(offset),
    }
}

#[test]
fn unknown_plugin_type_is_skipped_and_others_still_load() {
    let (mut data, registry_offset, offsets) = account(
        asset_base(),
        &[
            (
                Plugin::FreezeDelegate(FreezeDelegate { frozen: false }),
                PluginAuthority::Owner,
            ),
            (
                Plugin::Edition(Edition { number: 1 }),
                PluginAuthority::UpdateAuthority,
            ),
        ],
    );
    // Give the first record a type this client does not know and point it at bytes that are
    // not a valid `Plugin`: it must be skipped, not deserialized.
    data[registry_offset + 1 + 4] = u8::MAX; // key, vec len, then record[0].plugin_type
    data[offsets[0] as usize] = u8::MAX;

    let asset = Asset::from_bytes(&data).unwrap();
    assert!(asset.plugin_list.freeze_delegate.is_none());
    let edition = asset.plugin_list.edition.as_ref().unwrap();
    assert_eq!(
        edition.base,
        base_plugin(PluginAuthority::UpdateAuthority, offsets[1])
    );
    assert_eq!(edition.edition, Edition { number: 1 });
}

#[test]
fn duplicate_plugin_type_last_record_wins() {
    for base in [asset_base(), collection_base()] {
        let is_asset = base[0] == Key::AssetV1 as u8;
        let (data, _, offsets) = account(
            base,
            &[
                (
                    Plugin::Edition(Edition { number: 1 }),
                    PluginAuthority::Owner,
                ),
                (
                    Plugin::Edition(Edition { number: 2 }),
                    PluginAuthority::UpdateAuthority,
                ),
            ],
        );
        let plugin_list = if is_asset {
            Asset::from_bytes(&data).unwrap().plugin_list
        } else {
            Collection::from_bytes(&data).unwrap().plugin_list
        };

        let edition = plugin_list.edition.as_ref().unwrap();
        assert_eq!(
            edition.base,
            base_plugin(PluginAuthority::UpdateAuthority, offsets[1])
        );
        assert_eq!(edition.edition, Edition { number: 2 });
    }
}

#[test]
fn malformed_plugin_after_a_valid_one_returns_err() {
    let royalties = Royalties {
        basis_points: 500,
        creators: vec![Creator {
            address: Pubkey::new_from_array([4; 32]),
            percentage: 100,
        }],
        rule_set: RuleSet::None,
    };
    let plugins = [
        (
            Plugin::Edition(Edition { number: 1 }),
            PluginAuthority::Owner,
        ),
        (
            Plugin::Royalties(royalties),
            PluginAuthority::UpdateAuthority,
        ),
    ];

    for base in [asset_base(), collection_base()] {
        let is_asset = base[0] == Key::AssetV1 as u8;
        let (good, _, offsets) = account(base, &plugins);
        let parse = |data: &[u8]| {
            if is_asset {
                Asset::from_bytes(data).map(drop)
            } else {
                Collection::from_bytes(data).map(drop)
            }
        };
        assert!(parse(&good).is_ok());

        // Invalid `Plugin` variant tag in the second plugin.
        let mut bad_tag = good.clone();
        bad_tag[offsets[1] as usize] = u8::MAX;
        assert!(parse(&bad_tag).is_err());

        // The Royalties creators vec claims more entries than the account holds.
        let mut truncated = good.clone();
        let creators_len = offsets[1] as usize + 1 + 2; // tag, basis_points
        truncated[creators_len..creators_len + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&truncated).is_err());
    }
}
