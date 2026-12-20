#![forbid(unsafe_code)]

//! `turul-rt-macros`: the `#[turul_rt::test]` attribute, re-exported by `turul-rt` with its `macros` feature.

use proc_macro::TokenStream;
use quote::quote;
use syn::parse::Parser;
use syn::{Error, ItemFn, LitInt, Path, ReturnType, parse_macro_input};

/// Runs an async test function on a runtime the test names.
///
/// ```ignore
/// #[turul_rt::test(runtime = turul_rt_tokio::Runtime, start_paused)]
/// async fn a_sleep_takes_no_real_time() {
///     turul_rt::RuntimeHandle::current().sleep(turul_rt::Duration::from_secs(3600)).await;
/// }
/// ```
///
/// Arguments:
///
/// - `runtime = <path>` (required): a type that implements `turul_rt::testing::TestRuntime`.
/// - `start_paused`: the runtime's monotonic clock starts stopped (`TestOptions::start_paused`).
/// - `worker_threads = <n>`: a multi-threaded runtime with `n` workers; without it the runtime runs on the test thread.
///
/// A paused clock moves only the monotonic clock: `wall_now` stays real. tokio's paused clock also jumps to the next
/// timer when every task is idle, so a test that awaits a timer without advancing the clock completes at once.
///
/// The function takes no parameters. It may return anything a `#[test]` function may.
#[proc_macro_attribute]
pub fn test(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    match expand(arguments, function) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn expand(arguments: TokenStream, function: ItemFn) -> Result<proc_macro2::TokenStream, Error> {
    let mut runtime: Option<Path> = None;
    let mut start_paused = false;
    let mut worker_threads: Option<usize> = None;
    syn::meta::parser(|argument| {
        if argument.path.is_ident("runtime") {
            runtime = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("start_paused") {
            start_paused = true;
        } else if argument.path.is_ident("worker_threads") {
            worker_threads = Some(argument.value()?.parse::<LitInt>()?.base10_parse()?);
        } else {
            return Err(argument.error(
                "unknown argument; expected `runtime`, `start_paused` or `worker_threads`",
            ));
        }
        Ok(())
    })
    .parse(arguments)?;

    let Some(runtime) = runtime else {
        return Err(Error::new_spanned(
            &function.sig.ident,
            "expected `runtime = <path to a type that implements turul_rt::testing::TestRuntime>`",
        ));
    };
    if function.sig.asyncness.is_none() {
        return Err(Error::new_spanned(
            function.sig.fn_token,
            "the test function must be `async`",
        ));
    }
    if !function.sig.inputs.is_empty() {
        return Err(Error::new_spanned(
            &function.sig.inputs,
            "the test function takes no parameters",
        ));
    }

    let ItemFn {
        attrs,
        vis,
        sig,
        block,
        ..
    } = function;
    let name = sig.ident;
    let output = match sig.output {
        ReturnType::Default => quote!(),
        ReturnType::Type(arrow, ty) => quote!(#arrow #ty),
    };
    let worker_threads = match worker_threads {
        Some(count) => quote!(::core::option::Option::Some(#count)),
        None => quote!(::core::option::Option::None),
    };

    Ok(quote! {
        #(#attrs)*
        #[::core::prelude::v1::test]
        #vis fn #name() #output {
            let mut options = ::turul_rt::testing::TestOptions::default();
            options.start_paused = #start_paused;
            options.worker_threads = #worker_threads;
            let runtime = <#runtime as ::turul_rt::testing::TestRuntime>::new(&options)
                .expect("the test runtime could not be built");
            ::turul_rt::testing::TestRuntime::block_on(&runtime, async move #block)
        }
    })
}
