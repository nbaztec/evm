#![doc = include_str!("../README.md")]
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/alloy-rs/core/main/assets/alloy.jpg",
    html_favicon_url = "https://raw.githubusercontent.com/alloy-rs/core/main/assets/favicon.ico"
)]
#![cfg_attr(not(test), warn(unused_crate_dependencies))]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(not(feature = "std"), no_std)]

pub use alloy_evm::op::{spec, spec_by_timestamp_after_bedrock};

use alloy_evm::{precompiles::PrecompilesMap, Database, Evm, EvmEnv, EvmFactory};
use alloy_primitives::{Address, Bytes};
use core::{
    fmt::Debug,
    ops::{Deref, DerefMut},
};
use revm::{
    context::{result::HaltReason, BlockEnv, TxEnv},
    context_interface::result::{EVMError, ResultAndState},
    handler::{instructions::EthInstructions, PrecompileProvider},
    inspector::NoOpInspector,
    interpreter::{interpreter::EthInterpreter, InterpreterResult},
    Context, ExecuteEvm, InspectEvm, Inspector, SystemCallEvm,
};
use zksync_os_revm::{
    precompiles::ZKsyncPrecompiles, DefaultZk, ZKsyncTx, ZKsyncTxError, ZkBuilder, ZkContext,
    ZkSpecId,
};

/// OP EVM implementation.
///
/// This is a wrapper type around the `revm` evm with optional [`Inspector`] (tracing)
/// support. [`Inspector`] support is configurable at runtime because it's part of the underlying
/// [`ZKsyncEvm`](zksync_os_revm::ZKsyncEvm) type.
#[allow(missing_debug_implementations)] // missing revm::ZkContext Debug impl
pub struct ZKsyncEvm<DB: Database, I, P> {
    inner: zksync_os_revm::ZKsyncEvm<
        ZkContext<DB>,
        I,
        EthInstructions<EthInterpreter, ZkContext<DB>>,
        P,
    >,
    inspect: bool,
}

impl<DB: Database, I, P> ZKsyncEvm<DB, I, P> {
    /// Provides a reference to the EVM context.
    pub const fn ctx(&self) -> &ZkContext<DB> {
        &self.inner.0.ctx
    }

    /// Provides a mutable reference to the EVM context.
    pub const fn ctx_mut(&mut self) -> &mut ZkContext<DB> {
        &mut self.inner.0.ctx
    }
}

impl<DB: Database, I, P> ZKsyncEvm<DB, I, P> {
    /// Creates a new OP EVM instance.
    ///
    /// The `inspect` argument determines whether the configured [`Inspector`] of the given
    /// [`ZKsyncEvm`](op_revm::ZKsyncEvm) should be invoked on [`Evm::transact`].
    pub const fn new(
        evm: zksync_os_revm::ZKsyncEvm<
            ZkContext<DB>,
            I,
            EthInstructions<EthInterpreter, ZkContext<DB>>,
            P,
        >,
        inspect: bool,
    ) -> Self {
        Self { inner: evm, inspect }
    }
}

impl<DB: Database, I, P> Deref for ZKsyncEvm<DB, I, P> {
    type Target = ZkContext<DB>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.ctx()
    }
}

impl<DB: Database, I, P> DerefMut for ZKsyncEvm<DB, I, P> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.ctx_mut()
    }
}

impl<DB, I, P> Evm for ZKsyncEvm<DB, I, P>
// where
//     DB: Database,
//     I: Inspector<ZkContext<DB>>,
//     P: PrecompileProvider<ZkContext<DB>, Output =
// InterpreterResult>, {
//     type DB = DB;
//     type Tx = ZKsyncTx<TxEnv>;
//     type Error = EVMError<DB::Error,
// zksync_os_revm::ZKsyncTxError>;     type HaltReason =
// HaltReason;     type Spec = ZkSpecId;
//     type BlockEnv = BlockEnv;
//     type Precompiles = P;
//     type Inspector = I;
where
    DB: Database,
    I: Inspector<ZkContext<DB>>,
    P: PrecompileProvider<ZkContext<DB>, Output = InterpreterResult>,
{
    type DB = DB;
    type Tx = ZKsyncTx<TxEnv>;
    type Error = EVMError<DB::Error, ZKsyncTxError>;
    type HaltReason = HaltReason;
    type Spec = ZkSpecId;
    type BlockEnv = BlockEnv;
    type Precompiles = P;
    type Inspector = I;

    fn block(&self) -> &BlockEnv {
        &self.block
    }

    fn chain_id(&self) -> u64 {
        self.cfg.chain_id
    }

    fn transact_raw(
        &mut self,
        tx: Self::Tx,
    ) -> Result<ResultAndState<Self::HaltReason>, Self::Error> {
        if self.inspect {
            self.inner.inspect_tx(tx)
        } else {
            self.inner.transact(tx)
        }
    }

    fn transact_system_call(
        &mut self,
        caller: Address,
        contract: Address,
        data: Bytes,
    ) -> Result<ResultAndState<Self::HaltReason>, Self::Error> {
        self.inner.system_call_with_caller(caller, contract, data)
    }

    fn finish(self) -> (Self::DB, EvmEnv<Self::Spec>) {
        let Context { block: block_env, cfg: cfg_env, journaled_state, .. } = self.inner.0.ctx;

        (journaled_state.database, EvmEnv { block_env, cfg_env })
    }

    fn set_inspector_enabled(&mut self, enabled: bool) {
        self.inspect = enabled;
    }

    fn components(&self) -> (&Self::DB, &Self::Inspector, &Self::Precompiles) {
        (
            &self.inner.0.ctx.journaled_state.database,
            &self.inner.0.inspector,
            &self.inner.0.precompiles,
        )
    }

    fn components_mut(&mut self) -> (&mut Self::DB, &mut Self::Inspector, &mut Self::Precompiles) {
        (
            &mut self.inner.0.ctx.journaled_state.database,
            &mut self.inner.0.inspector,
            &mut self.inner.0.precompiles,
        )
    }
}

/// Factory producing [`ZKsyncEvm`]s.
#[derive(Debug, Default, Clone, Copy)]
#[non_exhaustive]
pub struct ZKsyncEvmFactory;

impl EvmFactory for ZKsyncEvmFactory {
    type Evm<DB: Database, I: Inspector<ZkContext<DB>>> = ZKsyncEvm<DB, I, Self::Precompiles>;
    type Context<DB: Database> = ZkContext<DB>;
    type Tx = ZKsyncTx<TxEnv>;
    type Error<DBError: core::error::Error + Send + Sync + 'static> =
        EVMError<DBError, ZKsyncTxError>;
    type HaltReason = HaltReason;
    type Spec = ZkSpecId;
    type BlockEnv = BlockEnv;
    type Precompiles = PrecompilesMap;

    fn create_evm<DB: Database>(
        &self,
        db: DB,
        input: EvmEnv<Self::Spec>,
    ) -> Self::Evm<DB, NoOpInspector> {
        let spec_id = input.cfg_env.spec;
        ZKsyncEvm {
            inner: ZkContext::default()
                .with_db(db)
                .with_block(input.block_env)
                .with_cfg(input.cfg_env)
                .build_zk_with_inspector(NoOpInspector {})
                .with_precompiles(PrecompilesMap::from_static(
                    ZKsyncPrecompiles::new_with_spec(spec_id).precompiles(),
                )),
            inspect: false,
        }
    }

    fn create_evm_with_inspector<DB: Database, I: Inspector<Self::Context<DB>>>(
        &self,
        db: DB,
        input: EvmEnv<Self::Spec>,
        inspector: I,
    ) -> Self::Evm<DB, I> {
        let spec_id = input.cfg_env.spec;
        ZKsyncEvm {
            inner: ZkContext::default()
                .with_db(db)
                .with_block(input.block_env)
                .with_cfg(input.cfg_env)
                .build_zk_with_inspector(inspector)
                .with_precompiles(PrecompilesMap::from_static(
                    ZKsyncPrecompiles::new_with_spec(spec_id).precompiles(),
                )),
            inspect: true,
        }
    }
}
