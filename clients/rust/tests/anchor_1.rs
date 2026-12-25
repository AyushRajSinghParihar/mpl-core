#![cfg(feature = "anchor-1")]

use anchor_lang_1::{
    error::ErrorCode,
    prelude::{Account, AccountInfo, Pubkey},
    AnchorSerialize,
};
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1},
    types::{Key, UpdateAuthority},
};

const AUTHORITY: Pubkey = Pubkey::new_from_array([1; 32]);

fn serialize<T: AnchorSerialize>(value: &T) -> Vec<u8> {
    let mut data = vec![];
    value.serialize(&mut data).unwrap();
    data
}

fn asset() -> BaseAssetV1 {
    BaseAssetV1 {
        key: Key::AssetV1,
        owner: AUTHORITY,
        update_authority: UpdateAuthority::Address(AUTHORITY),
        name: "asset".to_string(),
        uri: "https://example.com/asset".to_string(),
        seq: None,
    }
}

fn collection() -> BaseCollectionV1 {
    BaseCollectionV1 {
        key: Key::CollectionV1,
        update_authority: AUTHORITY,
        name: "collection".to_string(),
        uri: "https://example.com/collection".to_string(),
        num_minted: 1,
        current_size: 1,
    }
}

/// `Account::try_from` needs `&'a AccountInfo<'a>`, so leak the account data.
fn account_info(owner: Pubkey, data: Vec<u8>) -> &'static AccountInfo<'static> {
    Box::leak(Box::new(AccountInfo::new(
        Box::leak(Box::new(Pubkey::new_from_array([2; 32]))),
        false,
        false,
        Box::leak(Box::new(1)),
        data.leak(),
        Box::leak(Box::new(owner)),
        false,
    )))
}

#[test]
fn loads_asset_and_collection() {
    let info = account_info(mpl_core::ID, serialize(&asset()));
    let account = Account::<BaseAssetV1>::try_from(info).unwrap();
    assert_eq!(account.into_inner(), asset());

    let info = account_info(mpl_core::ID, serialize(&collection()));
    let account = Account::<BaseCollectionV1>::try_from(info).unwrap();
    assert_eq!(account.into_inner(), collection());
}

#[test]
fn rejects_account_with_wrong_owner() {
    let info = account_info(AUTHORITY, serialize(&asset()));
    assert_eq!(
        Account::<BaseAssetV1>::try_from(info).unwrap_err(),
        ErrorCode::AccountOwnedByWrongProgram.into()
    );

    let info = account_info(AUTHORITY, serialize(&collection()));
    assert_eq!(
        Account::<BaseCollectionV1>::try_from(info).unwrap_err(),
        ErrorCode::AccountOwnedByWrongProgram.into()
    );
}

#[test]
fn rejects_truncated_account_data() {
    let mut data = serialize(&asset());
    data.pop();
    data.pop();
    let info = account_info(mpl_core::ID, data);
    assert!(Account::<BaseAssetV1>::try_from(info).is_err());
}
