#[cfg(feature = "anchor")]
use anchor_lang::prelude::AnchorDeserialize as CrateDeserialize;
#[cfg(not(feature = "anchor"))]
use borsh::BorshDeserialize as CrateDeserialize;
use num_traits::FromPrimitive;
use solana_program::{account_info::AccountInfo, pubkey::Pubkey};

use crate::{
    accounts::{BaseAssetV1, BaseCollectionV1, PluginHeaderV1},
    errors::MplCoreError,
    types::{
        ExternalPluginAdapter, ExternalPluginAdapterKey, ExternalPluginAdapterType, LinkedDataKey,
        Plugin, PluginAuthority, PluginType, RegistryRecord,
    },
    AddBlockerPlugin, AppDataWithData, AttributesPlugin, AutographPlugin, BaseAuthority,
    BasePlugin, BubblegumV2Plugin, BurnDelegatePlugin, DataBlob, DataSectionWithData,
    EditionPlugin, ExternalPluginAdaptersList, ExternalRegistryRecordSafe, FreezeDelegatePlugin,
    FreezeExecutePlugin, GroupsPlugin, ImmutableMetadataPlugin, LifecycleHookWithData,
    MasterEditionPlugin, PermanentBurnDelegatePlugin, PermanentFreezeDelegatePlugin,
    PermanentFreezeExecutePlugin, PermanentTransferDelegatePlugin, PluginRegistryV1Safe,
    PluginsList, RegistryRecordSafe, RoyaltiesPlugin, SolanaAccount, TransferDelegatePlugin,
    UpdateDelegatePlugin, VerifiedCreatorsPlugin,
};

/// Fetch the plugin from the registry.
pub fn fetch_plugin<T: DataBlob + SolanaAccount, U: CrateDeserialize>(
    account: &AccountInfo,
    plugin_type: PluginType,
) -> Result<(PluginAuthority, U, usize), std::io::Error> {
    let asset = T::load(account, 0)?;

    if asset.len() == account.data_len() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            MplCoreError::PluginNotFound.to_string(),
        ));
    }

    let header = PluginHeaderV1::from_bytes(&(*account.data).borrow()[asset.len()..])?;
    let plugin_registry = PluginRegistryV1Safe::from_bytes(
        &(*account.data).borrow()[header.plugin_registry_offset as usize..],
    )?;

    // Find the plugin in the registry.
    let registry_record = plugin_registry
        .registry
        .iter()
        .find(|record| {
            if let Some(plugin) = PluginType::from_u8(record.plugin_type) {
                plugin == plugin_type
            } else {
                false
            }
        })
        .ok_or(std::io::Error::new(
            std::io::ErrorKind::Other,
            MplCoreError::PluginNotFound.to_string(),
        ))?;

    // Deserialize the plugin.
    let plugin =
        Plugin::deserialize(&mut &(*account.data).borrow()[(registry_record.offset as usize)..])?;

    if PluginType::from(&plugin) != plugin_type {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            MplCoreError::PluginNotFound.to_string(),
        ));
    }

    let inner = U::deserialize(
        &mut &(*account.data).borrow()[registry_record.offset.checked_add(1).ok_or(
            std::io::Error::new(
                std::io::ErrorKind::Other,
                MplCoreError::NumericalOverflow.to_string(),
            ),
        )? as usize..],
    )?;

    // Return the plugin and its authority.
    Ok((
        registry_record.authority.clone(),
        inner,
        registry_record.offset as usize,
    ))
}

/// Fetch the plugin on an asset.
pub fn fetch_asset_plugin<U: CrateDeserialize>(
    account: &AccountInfo,
    plugin_type: PluginType,
) -> Result<(PluginAuthority, U, usize), std::io::Error> {
    fetch_plugin::<BaseAssetV1, U>(account, plugin_type)
}

/// Fetch the plugin on a collection.
pub fn fetch_collection_plugin<U: CrateDeserialize>(
    account: &AccountInfo,
    plugin_type: PluginType,
) -> Result<(PluginAuthority, U, usize), std::io::Error> {
    fetch_plugin::<BaseCollectionV1, U>(account, plugin_type)
}

/// Fetch the plugin registry, dropping any unknown plugins (i.e. `PluginType`s that are too new
///  for this client to know about).
pub fn fetch_plugins(account_data: &[u8]) -> Result<Vec<RegistryRecord>, std::io::Error> {
    let asset = BaseAssetV1::from_bytes(account_data)?;

    let header = PluginHeaderV1::from_bytes(&account_data[asset.len()..])?;
    let plugin_registry = PluginRegistryV1Safe::from_bytes(
        &account_data[(header.plugin_registry_offset as usize)..],
    )?;

    let filtered_plugin_registry = plugin_registry
        .registry
        .iter()
        .filter_map(|record| {
            PluginType::from_u8(record.plugin_type).map(|plugin_type| RegistryRecord {
                plugin_type,
                authority: record.authority.clone(),
                offset: record.offset,
            })
        })
        .collect();

    Ok(filtered_plugin_registry)
}

/// Fetch the external plugin adapter from the registry.
pub fn fetch_external_plugin_adapter<T: DataBlob + SolanaAccount, U: CrateDeserialize>(
    account: &AccountInfo,
    core: Option<&T>,
    plugin_key: &ExternalPluginAdapterKey,
) -> Result<(PluginAuthority, U, usize), std::io::Error> {
    let registry_record = fetch_external_registry_record(account, core, plugin_key)?;

    let inner = U::deserialize(
        &mut &(*account.data).borrow()[registry_record.offset.checked_add(1).ok_or(
            std::io::Error::new(
                std::io::ErrorKind::Other,
                MplCoreError::NumericalOverflow.to_string(),
            ),
        )? as usize..],
    )?;

    // Return the plugin and its authority.
    Ok((
        registry_record.authority.clone(),
        inner,
        registry_record.offset as usize,
    ))
}

/// Fetch the external plugin adapter from the registry.
pub fn fetch_wrapped_external_plugin_adapter<T: DataBlob + SolanaAccount>(
    account: &AccountInfo,
    core: Option<&T>,
    plugin_key: &ExternalPluginAdapterKey,
) -> Result<(ExternalRegistryRecordSafe, ExternalPluginAdapter), std::io::Error> {
    let registry_record = fetch_external_registry_record(account, core, plugin_key)?;

    // Deserialize the plugin.
    let plugin = ExternalPluginAdapter::deserialize(
        &mut &(*account.data).borrow()[registry_record.offset as usize..],
    )?;

    // Return the plugin and its authority.
    Ok((registry_record, plugin))
}

// Helper to unwrap optional data offset and data length.
fn unwrap_data_offset_and_data_len(
    data_offset: Option<u64>,
    data_len: Option<u64>,
) -> Result<(usize, usize), std::io::Error> {
    let data_offset = data_offset.ok_or(std::io::Error::new(
        std::io::ErrorKind::Other,
        MplCoreError::InvalidPlugin.to_string(),
    ))?;

    let data_len = data_len.ok_or(std::io::Error::new(
        std::io::ErrorKind::Other,
        MplCoreError::InvalidPlugin.to_string(),
    ))?;

    Ok((data_offset as usize, data_len as usize))
}

/// Fetch the external plugin adapter data offset and length.  These can be used to
/// directly slice the account data for use of the external plugin adapter data.
pub fn fetch_external_plugin_adapter_data_info<T: DataBlob + SolanaAccount>(
    account: &AccountInfo,
    core: Option<&T>,
    plugin_key: &ExternalPluginAdapterKey,
) -> Result<(usize, usize), std::io::Error> {
    let registry_record = fetch_external_registry_record(account, core, plugin_key)?;
    let (data_offset, data_len) =
        unwrap_data_offset_and_data_len(registry_record.data_offset, registry_record.data_len)?;

    // Return the data offset and length.
    Ok((data_offset, data_len))
}

// Internal helper to fetch just the external registry record for the external plugin key.
fn fetch_external_registry_record<T: DataBlob + SolanaAccount>(
    account: &AccountInfo,
    core: Option<&T>,
    plugin_key: &ExternalPluginAdapterKey,
) -> Result<ExternalRegistryRecordSafe, std::io::Error> {
    let size = match core {
        Some(core) => core.len(),
        None => {
            let asset = T::load(account, 0)?;

            if asset.len() == account.data_len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    MplCoreError::ExternalPluginAdapterNotFound.to_string(),
                ));
            }

            asset.len()
        }
    };

    let header = PluginHeaderV1::from_bytes(&(*account.data).borrow()[size..])?;
    let plugin_registry = PluginRegistryV1Safe::from_bytes(
        &(*account.data).borrow()[header.plugin_registry_offset as usize..],
    )?;

    // Find and return the registry record.
    let result = find_external_plugin_adapter(&plugin_registry, plugin_key, account)?;
    result.1.cloned().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::Other,
            MplCoreError::ExternalPluginAdapterNotFound.to_string(),
        )
    })
}

/// List all plugins in an account, dropping any unknown plugins (i.e. `PluginType`s that are too
/// new for this client to know about). Note this also does not support external plugin adapters for now,
/// and will be updated when those are defined.
pub fn list_plugins(account_data: &[u8]) -> Result<Vec<PluginType>, std::io::Error> {
    let asset = BaseAssetV1::from_bytes(account_data)?;
    let header = PluginHeaderV1::from_bytes(&account_data[asset.len()..])?;
    let plugin_registry = PluginRegistryV1Safe::from_bytes(
        &account_data[(header.plugin_registry_offset as usize)..],
    )?;

    Ok(plugin_registry
        .registry
        .iter()
        .filter_map(|registry_record| PluginType::from_u8(registry_record.plugin_type))
        .collect())
}

// Deserialize the plugins in a slice of `RegistryRecordSafe` into `acc`, dropping any unknown
// plugins (i.e. `PluginType`s that are too new for this client to know about).
pub(crate) fn registry_records_to_plugin_list(
    registry_records: &[RegistryRecordSafe],
    account_data: &[u8],
    acc: &mut PluginsList,
) -> Result<(), std::io::Error> {
    for record in registry_records {
        if PluginType::from_u8(record.plugin_type).is_some() {
            let authority: BaseAuthority = record.authority.clone().into();
            let base = BasePlugin {
                authority,
                offset: Some(record.offset),
            };
            let plugin = Plugin::deserialize(&mut &account_data[record.offset as usize..])?;

            match plugin {
                Plugin::Royalties(royalties) => {
                    acc.royalties = Some(RoyaltiesPlugin { base, royalties });
                }
                Plugin::FreezeDelegate(freeze_delegate) => {
                    acc.freeze_delegate = Some(FreezeDelegatePlugin {
                        base,
                        freeze_delegate,
                    });
                }
                Plugin::BurnDelegate(burn_delegate) => {
                    acc.burn_delegate = Some(BurnDelegatePlugin {
                        base,
                        burn_delegate,
                    });
                }
                Plugin::TransferDelegate(transfer_delegate) => {
                    acc.transfer_delegate = Some(TransferDelegatePlugin {
                        base,
                        transfer_delegate,
                    });
                }
                Plugin::UpdateDelegate(update_delegate) => {
                    acc.update_delegate = Some(UpdateDelegatePlugin {
                        base,
                        update_delegate,
                    });
                }
                Plugin::PermanentFreezeDelegate(permanent_freeze_delegate) => {
                    acc.permanent_freeze_delegate = Some(PermanentFreezeDelegatePlugin {
                        base,
                        permanent_freeze_delegate,
                    });
                }
                Plugin::Attributes(attributes) => {
                    acc.attributes = Some(AttributesPlugin { base, attributes });
                }
                Plugin::PermanentTransferDelegate(permanent_transfer_delegate) => {
                    acc.permanent_transfer_delegate = Some(PermanentTransferDelegatePlugin {
                        base,
                        permanent_transfer_delegate,
                    })
                }
                Plugin::PermanentBurnDelegate(permanent_burn_delegate) => {
                    acc.permanent_burn_delegate = Some(PermanentBurnDelegatePlugin {
                        base,
                        permanent_burn_delegate,
                    })
                }
                Plugin::Edition(edition) => acc.edition = Some(EditionPlugin { base, edition }),
                Plugin::MasterEdition(master_edition) => {
                    acc.master_edition = Some(MasterEditionPlugin {
                        base,
                        master_edition,
                    })
                }
                Plugin::AddBlocker(add_blocker) => {
                    acc.add_blocker = Some(AddBlockerPlugin { base, add_blocker })
                }
                Plugin::ImmutableMetadata(immutable_metadata) => {
                    acc.immutable_metadata = Some(ImmutableMetadataPlugin {
                        base,
                        immutable_metadata,
                    })
                }
                Plugin::VerifiedCreators(verified_creators) => {
                    acc.verified_creators = Some(VerifiedCreatorsPlugin {
                        base,
                        verified_creators,
                    })
                }
                Plugin::Autograph(autograph) => {
                    acc.autograph = Some(AutographPlugin { base, autograph })
                }
                Plugin::BubblegumV2(bubblegum_v2) => {
                    acc.bubblegum_v2 = Some(BubblegumV2Plugin { base, bubblegum_v2 })
                }
                Plugin::Groups(groups) => acc.groups = Some(GroupsPlugin { base, groups }),
                Plugin::FreezeExecute(freeze_execute) => {
                    acc.freeze_execute = Some(FreezeExecutePlugin {
                        base,
                        freeze_execute,
                    })
                }
                Plugin::PermanentFreezeExecute(permanent_freeze_execute) => {
                    acc.permanent_freeze_execute = Some(PermanentFreezeExecutePlugin {
                        base,
                        permanent_freeze_execute,
                    })
                }
            }
        }
    }

    Ok(())
}

// Convert a slice of `AdapterRegistryRecordSafe` into the `ExternalPluginAdaptersList` type, dropping any unknown
// plugins (i.e. `ExternalPluginAdapterType`s that are too new for this client to know about).
pub(crate) fn registry_records_to_external_plugin_adapter_list(
    registry_records: &[ExternalRegistryRecordSafe],
    account_data: &[u8],
) -> Result<ExternalPluginAdaptersList, std::io::Error> {
    let result = registry_records.iter().try_fold(
        ExternalPluginAdaptersList::default(),
        |mut acc, record| {
            if ExternalPluginAdapterType::from_u8(record.plugin_type).is_some() {
                let plugin = ExternalPluginAdapter::deserialize(
                    &mut &account_data[record.offset as usize..],
                )?;

                match plugin {
                    ExternalPluginAdapter::LifecycleHook(lifecycle_hook) => {
                        let (data_offset, data_len) =
                            unwrap_data_offset_and_data_len(record.data_offset, record.data_len)?;

                        acc.lifecycle_hooks.push(LifecycleHookWithData {
                            base: lifecycle_hook,
                            data_offset,
                            data_len,
                        })
                    }
                    ExternalPluginAdapter::LinkedLifecycleHook(lifecycle_hook) => {
                        acc.linked_lifecycle_hooks.push(lifecycle_hook)
                    }
                    ExternalPluginAdapter::Oracle(oracle) => acc.oracles.push(oracle),
                    ExternalPluginAdapter::AppData(app_data) => {
                        let (data_offset, data_len) =
                            unwrap_data_offset_and_data_len(record.data_offset, record.data_len)?;

                        acc.app_data.push(AppDataWithData {
                            base: app_data,
                            data_offset,
                            data_len,
                        })
                    }
                    ExternalPluginAdapter::LinkedAppData(app_data) => {
                        acc.linked_app_data.push(app_data)
                    }
                    ExternalPluginAdapter::DataSection(data_section) => {
                        let (data_offset, data_len) =
                            unwrap_data_offset_and_data_len(record.data_offset, record.data_len)?;

                        acc.data_sections.push(DataSectionWithData {
                            base: data_section,
                            data_offset,
                            data_len,
                        })
                    }
                    ExternalPluginAdapter::AgentIdentity(agent_identity) => {
                        acc.agent_identities.push(agent_identity)
                    }
                }
            }
            Ok(acc)
        },
    );

    result
}

pub(crate) fn find_external_plugin_adapter<'b>(
    plugin_registry: &'b PluginRegistryV1Safe,
    plugin_key: &ExternalPluginAdapterKey,
    account: &AccountInfo<'_>,
) -> Result<(Option<usize>, Option<&'b ExternalRegistryRecordSafe>), std::io::Error> {
    let mut result = (None, None);
    for (i, record) in plugin_registry.external_registry.iter().enumerate() {
        if record.plugin_type == ExternalPluginAdapterType::from(plugin_key) as u8
            && (match plugin_key {
                ExternalPluginAdapterKey::LifecycleHook(address)
                | ExternalPluginAdapterKey::Oracle(address)
                | ExternalPluginAdapterKey::LinkedLifecycleHook(address) => {
                    let pubkey_offset = record.offset.checked_add(1).ok_or(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        MplCoreError::NumericalOverflow,
                    ))?;
                    address
                        == &match Pubkey::deserialize(
                            &mut &account.data.borrow()[pubkey_offset as usize..],
                        ) {
                            Ok(address) => address,
                            Err(_) => {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::Other,
                                    Box::<dyn std::error::Error + Send + Sync>::from(
                                        MplCoreError::DeserializationError,
                                    ),
                                ))
                            }
                        }
                }
                ExternalPluginAdapterKey::AppData(authority) => {
                    let authority_offset =
                        record.offset.checked_add(1).ok_or(std::io::Error::new(
                            std::io::ErrorKind::Other,
                            MplCoreError::NumericalOverflow,
                        ))?;
                    authority
                        == &match PluginAuthority::deserialize(
                            &mut &account.data.borrow()[authority_offset as usize..],
                        ) {
                            Ok(authority) => authority,
                            Err(_) => {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::Other,
                                    Box::<dyn std::error::Error + Send + Sync>::from(
                                        MplCoreError::DeserializationError,
                                    ),
                                ))
                            }
                        }
                }
                ExternalPluginAdapterKey::LinkedAppData(authority) => {
                    let authority_offset =
                        record.offset.checked_add(1).ok_or(std::io::Error::new(
                            std::io::ErrorKind::Other,
                            MplCoreError::NumericalOverflow,
                        ))?;
                    authority
                        == &match PluginAuthority::deserialize(
                            &mut &account.data.borrow()[authority_offset as usize..],
                        ) {
                            Ok(authority) => authority,
                            Err(_) => {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::Other,
                                    Box::<dyn std::error::Error + Send + Sync>::from(
                                        MplCoreError::DeserializationError,
                                    ),
                                ))
                            }
                        }
                }
                ExternalPluginAdapterKey::DataSection(linked_data_key) => {
                    let linked_data_key_offset =
                        record.offset.checked_add(1).ok_or(std::io::Error::new(
                            std::io::ErrorKind::Other,
                            MplCoreError::NumericalOverflow,
                        ))?;
                    linked_data_key
                        == &match LinkedDataKey::deserialize(
                            &mut &account.data.borrow()[linked_data_key_offset as usize..],
                        ) {
                            Ok(linked_data_key) => linked_data_key,
                            Err(_) => {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::Other,
                                    Box::<dyn std::error::Error + Send + Sync>::from(
                                        MplCoreError::DeserializationError,
                                    ),
                                ))
                            }
                        }
                }
                // AgentIdentity is a unit variant key (only one per asset).
                ExternalPluginAdapterKey::AgentIdentity => true,
            })
        {
            result = (Some(i), Some(record));
            break;
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hooked::CrateSerialize,
        types::{
            AddBlocker, Attribute, Attributes, Autograph, AutographSignature, BubblegumV2,
            BurnDelegate, Creator, Edition, FreezeDelegate, FreezeExecute, Groups,
            ImmutableMetadata, Key, MasterEdition, PermanentBurnDelegate, PermanentFreezeDelegate,
            PermanentFreezeExecute, PermanentTransferDelegate, Royalties, RuleSet,
            TransferDelegate, UpdateAuthority, UpdateDelegate, VerifiedCreators,
            VerifiedCreatorsSignature,
        },
        Asset, Collection,
    };

    const AUTHORITY: Pubkey = Pubkey::new_from_array([1; 32]);
    const UNKNOWN_PLUGIN_TYPE: u8 = u8::MAX;

    fn all_plugins() -> Vec<Plugin> {
        vec![
            Plugin::Royalties(Royalties {
                basis_points: 500,
                creators: vec![Creator {
                    address: AUTHORITY,
                    percentage: 100,
                }],
                rule_set: RuleSet::None,
            }),
            Plugin::FreezeDelegate(FreezeDelegate { frozen: true }),
            Plugin::BurnDelegate(BurnDelegate {}),
            Plugin::TransferDelegate(TransferDelegate {}),
            Plugin::UpdateDelegate(UpdateDelegate {
                additional_delegates: vec![AUTHORITY],
            }),
            Plugin::PermanentFreezeDelegate(PermanentFreezeDelegate { frozen: true }),
            Plugin::Attributes(Attributes {
                attribute_list: vec![Attribute {
                    key: "key".to_string(),
                    value: "value".to_string(),
                }],
            }),
            Plugin::PermanentTransferDelegate(PermanentTransferDelegate {}),
            Plugin::PermanentBurnDelegate(PermanentBurnDelegate {}),
            Plugin::Edition(Edition { number: 7 }),
            Plugin::MasterEdition(MasterEdition {
                max_supply: Some(10),
                name: Some("name".to_string()),
                uri: None,
            }),
            Plugin::AddBlocker(AddBlocker {}),
            Plugin::ImmutableMetadata(ImmutableMetadata {}),
            Plugin::VerifiedCreators(VerifiedCreators {
                signatures: vec![VerifiedCreatorsSignature {
                    address: AUTHORITY,
                    verified: true,
                }],
            }),
            Plugin::Autograph(Autograph {
                signatures: vec![AutographSignature {
                    address: AUTHORITY,
                    message: "message".to_string(),
                }],
            }),
            Plugin::BubblegumV2(BubblegumV2 {}),
            Plugin::FreezeExecute(FreezeExecute { frozen: true }),
            Plugin::PermanentFreezeExecute(PermanentFreezeExecute { frozen: true }),
            Plugin::Groups(Groups {
                groups: vec![AUTHORITY],
            }),
        ]
    }

    fn append<T: CrateSerialize>(data: &mut Vec<u8>, value: &T) {
        value.serialize(data).unwrap();
    }

    /// Append the plugin header, plugins and plugin registry to the serialized base account. The
    /// registry starts with a record whose plugin type this client does not know about.
    fn append_plugins(data: &mut Vec<u8>, plugins: &[Plugin]) {
        let header_offset = data.len();
        let mut offset = header_offset + PluginHeaderV1::LEN;
        let mut plugin_data = vec![];
        let mut records = vec![(UNKNOWN_PLUGIN_TYPE, offset as u64)];
        for plugin in plugins {
            records.push((PluginType::from(plugin) as u8, offset as u64));
            let start = plugin_data.len();
            append(&mut plugin_data, plugin);
            offset += plugin_data.len() - start;
        }

        append(
            data,
            &PluginHeaderV1 {
                key: Key::PluginHeaderV1,
                plugin_registry_offset: offset as u64,
            },
        );
        data.extend(plugin_data);
        append(data, &Key::PluginRegistryV1);
        append(data, &(records.len() as u32));
        for (plugin_type, offset) in &records {
            append(data, plugin_type);
            append(data, &PluginAuthority::Address { address: AUTHORITY });
            append(data, offset);
        }
        append(data, &0u32); // No external plugin adapters.
    }

    fn asset_data() -> Vec<u8> {
        let mut data = vec![];
        append(
            &mut data,
            &BaseAssetV1 {
                key: Key::AssetV1,
                owner: AUTHORITY,
                update_authority: UpdateAuthority::Address(AUTHORITY),
                name: "name".to_string(),
                uri: "uri".to_string(),
                seq: None,
            },
        );
        data
    }

    fn collection_data() -> Vec<u8> {
        let mut data = vec![];
        append(
            &mut data,
            &BaseCollectionV1 {
                key: Key::CollectionV1,
                update_authority: AUTHORITY,
                name: "name".to_string(),
                uri: "uri".to_string(),
                num_minted: 1,
                current_size: 1,
            },
        );
        data
    }

    /// Turn the list back into plugins, in the order of `all_plugins`, checking that each one
    /// kept the authority and offset from its registry record.
    fn into_plugins(list: PluginsList, account_data: &[u8]) -> Vec<Plugin> {
        let mut plugins = vec![];
        macro_rules! collect {
            ($($field:ident => $variant:ident),* $(,)?) => {
                // No `..`, so a new plugin has to be added here too.
                let PluginsList { $($field),* } = list;
                $(
                    let entry = $field.expect(stringify!($field));
                    let plugin = Plugin::$variant(entry.$field);
                    assert_eq!(
                        entry.base.authority,
                        PluginAuthority::Address { address: AUTHORITY }.into()
                    );
                    let offset = entry.base.offset.unwrap() as usize;
                    assert_eq!(
                        Plugin::deserialize(&mut &account_data[offset..]).unwrap(),
                        plugin
                    );
                    plugins.push(plugin);
                )*
            };
        }
        collect!(
            royalties => Royalties,
            freeze_delegate => FreezeDelegate,
            burn_delegate => BurnDelegate,
            transfer_delegate => TransferDelegate,
            update_delegate => UpdateDelegate,
            permanent_freeze_delegate => PermanentFreezeDelegate,
            attributes => Attributes,
            permanent_transfer_delegate => PermanentTransferDelegate,
            permanent_burn_delegate => PermanentBurnDelegate,
            edition => Edition,
            master_edition => MasterEdition,
            add_blocker => AddBlocker,
            immutable_metadata => ImmutableMetadata,
            verified_creators => VerifiedCreators,
            autograph => Autograph,
            bubblegum_v2 => BubblegumV2,
            freeze_execute => FreezeExecute,
            permanent_freeze_execute => PermanentFreezeExecute,
            groups => Groups,
        );
        plugins
    }

    #[test]
    fn asset_deserializes_every_plugin() {
        let mut data = asset_data();
        append_plugins(&mut data, &all_plugins());

        let asset = Asset::from_bytes(&data).unwrap();

        assert_eq!(asset.base.name, "name");
        assert!(asset.plugin_header.is_some());
        assert_eq!(into_plugins(asset.plugin_list, &data), all_plugins());
    }

    #[test]
    fn collection_deserializes_every_plugin() {
        let mut data = collection_data();
        append_plugins(&mut data, &all_plugins());

        let collection = Collection::from_bytes(&data).unwrap();

        assert_eq!(collection.base.name, "name");
        assert!(collection.plugin_header.is_some());
        assert_eq!(into_plugins(collection.plugin_list, &data), all_plugins());
    }

    #[test]
    fn invalid_plugin_data_is_an_error() {
        for mut data in [asset_data(), collection_data()] {
            let plugin_offset = data.len() + PluginHeaderV1::LEN;
            append_plugins(&mut data, &[Plugin::BurnDelegate(BurnDelegate {})]);
            data[plugin_offset] = u8::MAX; // Not a `Plugin` variant.

            let result = match Key::from_slice(&data, 0).unwrap() {
                Key::AssetV1 => Asset::from_bytes(&data).map(|_| ()),
                _ => Collection::from_bytes(&data).map(|_| ()),
            };
            assert!(result.is_err());
        }
    }
}
