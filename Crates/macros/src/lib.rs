//! Procedural macros for the Ignit engine.
//!
//! The only export today is [`macro@main`], which replaces Ignit's
//! `make_desktop_main!` / `make_android_main!` / `make_ios_main!` macro trio
//! with a single attribute on the app's entrypoint.

use proc_macro::TokenStream;
use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::Span;
use quote::quote;
use syn::{FnArg, Ident, ItemFn, Pat, parse_macro_input};

/// Generates every platform entrypoint from a single app entrypoint.
///
/// Applied to a function taking
/// `Result<ignit::winit::event_loop::EventLoop<()>, ignit::winit::error::EventLoopError>`
/// as its first parameter, this emits a desktop `run()` plus the Android and
/// iOS entrypoints.
///
/// The example below cannot run as a doctest here because this crate does not
/// depend on the `ignit` facade; see the `ignit` crate documentation for a
/// compiling application example.
///
/// ```text
/// #[ignit::main]
/// pub fn entrypoint(
///     event_loop: Result<
///         ignit::winit::event_loop::EventLoop<()>,
///         ignit::winit::error::EventLoopError,
///     >,
/// ) {
///     let event_loop = event_loop.expect("Event Loop failure");
///     // ...
/// }
/// ```
///
/// `src/main.rs` then only needs `fn main() { <crate>::run(); }`.
///
/// The entrypoint receives the result of `EventLoop::builder().build()`
/// unwrapped, so it can report a failed event loop however it likes instead of
/// panicking inside a macro-generated function.
///
/// # Additional entrypoint arguments
///
/// Parameters after the event loop result become parameters of the generated
/// desktop `run()`, which forwards them to the entrypoint:
///
/// ```text
/// #[ignit::main]
/// pub fn entrypoint(
///     event_loop: Result<
///         ignit::winit::event_loop::EventLoop<()>,
///         ignit::winit::error::EventLoopError,
///     >,
///     options: Options,
/// ) {
///     // ...
/// }
///
/// // src/main.rs
/// fn main() {
///     my_game::run(Options::from_env());
/// }
/// ```
///
/// Android and iOS have no equivalent caller, so their generated entrypoints
/// construct additional arguments with [`Default::default`]. Those parameter
/// types therefore need a `Default` implementation to build for mobile.
/// Parameters must bind a plain identifier; `self` and `ref` bindings are
/// rejected.
#[proc_macro_attribute]
pub fn main(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);

    match expand_main(input) {
        Ok(expanded) => expanded.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn expand_main(input: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let ident = &input.sig.ident;
    let vis = &input.vis;
    let sig = &input.sig;
    let block = &input.block;
    let attrs = &input.attrs;

    let extra_args = extra_arguments(&input.sig)?;

    let run_params = extra_args.iter().map(|argument| &argument.pat_type);
    let run_forward = extra_args.iter().map(|argument| &argument.ident);
    let android_args = extra_args
        .iter()
        .map(|_| quote!(::core::default::Default::default()));
    let ios_args = extra_args
        .iter()
        .map(|_| quote!(::core::default::Default::default()));

    Ok(quote! {
        #(#attrs)*
        #vis #sig #block

        /// Builds the event loop and hands it to the entrypoint.
        ///
        /// Call this from `fn main()`; Android and iOS use their own
        /// entrypoints instead.
        #[allow(dead_code)]
        pub fn run(#(#run_params),*) {
            let event_loop = ::ignit::winit::event_loop::EventLoop::builder().build();

            #ident(event_loop #(, #run_forward)*);
        }

        #[cfg(target_os = "android")]
        #[allow(dead_code)]
        #[unsafe(no_mangle)]
        fn android_main(app: ::ignit::winit::platform::android::activity::AndroidApp) {
            ::ignit::logging::init();

            let _ = ::ignit::file_manager::FileManager::init_android_global(
                app.asset_manager(),
                app.internal_data_path(),
            );

            ::ignit::app::android_performance::init(&app);

            use ::ignit::winit::platform::android::EventLoopBuilderExtAndroid;

            let event_loop = match ::ignit::winit::event_loop::EventLoop::builder()
                .with_android_app(app)
                .build()
            {
                Ok(event_loop) => event_loop,
                Err(e) => {
                    ::ignit::logging::error!("Event loop build failed: {:?}", e);

                    // winit allows only one EventLoop per process. This
                    // android_main was invoked for a recreated activity in an
                    // already-running process, so there is nothing to do here.
                    // Return (and let this thread end) like Bevy does, leaving
                    // the original event loop alive so the app keeps running
                    // and resumes on the next open.
                    return;
                }
            };

            #ident(Ok(event_loop) #(, #android_args)*);

            // The event loop only returns when the app exits. Just return from
            // android_main; do not kill the process.
        }

        #[cfg(target_os = "ios")]
        #[allow(dead_code)]
        #[unsafe(no_mangle)]
        extern "C" fn ios_main() {
            ::ignit::logging::init();

            let _ = ::ignit::file_manager::FileManager::init_ios_global();

            let event_loop = ::ignit::winit::event_loop::EventLoop::builder().build();

            #ident(event_loop #(, #ios_args)*);
        }
    })
}

/// One entrypoint parameter after the event loop result.
struct ExtraArgument {
    pat_type: syn::PatType,
    ident: Ident,
}

/// Collects the entrypoint parameters that follow the event loop result.
///
/// The generated desktop `run()` forwards these by their bound identifier, so
/// they have to be plain value bindings.
fn extra_arguments(signature: &syn::Signature) -> syn::Result<Vec<ExtraArgument>> {
    let mut inputs = signature.inputs.iter();

    match inputs.next() {
        Some(FnArg::Typed(_)) => {}
        Some(FnArg::Receiver(receiver)) => {
            return Err(syn::Error::new_spanned(
                receiver,
                "`#[ignit::main]` entrypoints cannot take `self`",
            ));
        }
        None => {
            return Err(syn::Error::new_spanned(
                signature,
                "`#[ignit::main]` entrypoints must take the event loop result as their first parameter",
            ));
        }
    }

    inputs
        .map(|argument| match argument {
            FnArg::Receiver(receiver) => Err(syn::Error::new_spanned(
                receiver,
                "`#[ignit::main]` entrypoints cannot take `self`",
            )),
            FnArg::Typed(pat_type) => {
                let Pat::Ident(pat_ident) = pat_type.pat.as_ref() else {
                    return Err(syn::Error::new_spanned(
                        &pat_type.pat,
                        "`#[ignit::main]` entrypoint parameters after the event loop must bind a plain identifier",
                    ));
                };

                if pat_ident.by_ref.is_some() {
                    return Err(syn::Error::new_spanned(
                        &pat_type.pat,
                        "`#[ignit::main]` entrypoint parameters after the event loop cannot use `ref` bindings",
                    ));
                }

                Ok(ExtraArgument {
                    pat_type: pat_type.clone(),
                    ident: pat_ident.ident.clone(),
                })
            }
        })
        .collect()
}

/// Derives `ignit_ecs_bridge::EditableFields` for a struct with named fields.
///
/// Every included field's type must implement
/// `ignit_ecs_bridge::EditableValue`. Mark fields to leave out with
/// `#[editable(skip)]`.
#[proc_macro_derive(EditableFields, attributes(editable))]
pub fn editable_fields(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as syn::DeriveInput);
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let support = support_path();

    let syn::Data::Struct(data) = &input.data else {
        return syn::Error::new_spanned(name, "EditableFields only supports structs")
            .to_compile_error()
            .into();
    };

    let syn::Fields::Named(fields) = &data.fields else {
        return syn::Error::new_spanned(name, "EditableFields requires named fields")
            .to_compile_error()
            .into();
    };

    let included = fields
        .named
        .iter()
        .filter(|field| !is_skipped(&field.attrs))
        .filter_map(|field| field.ident.as_ref())
        .collect::<Vec<_>>();

    let pushes = included.iter().map(|ident| {
        quote! {
            fields.push(#support::EditableField {
                id: ::std::string::String::from(stringify!(#ident)),
                label: ::std::string::String::from(stringify!(#ident)),
                value: #support::EditableValue::to_edit_string(&self.#ident),
                kind: #support::EditableValue::edit_kind(&self.#ident),
            });
        }
    });

    let setters = included.iter().map(|ident| {
        quote! {
            stringify!(#ident) => {
                #support::EditableValue::set_from_str(&mut self.#ident, input)
            }
        }
    });

    quote! {
        impl #impl_generics #support::EditableFields for #name #ty_generics #where_clause {
            fn editable_fields(&self) -> ::std::vec::Vec<#support::EditableField> {
                let mut fields = ::std::vec::Vec::new();
                #(#pushes)*
                fields
            }

            fn set_editable_field(
                &mut self,
                id: &str,
                input: &str,
            ) -> ::std::result::Result<(), ::std::string::String> {
                match id {
                    #(#setters,)*
                    _ => ::std::result::Result::Err(::std::format!("unknown editable field `{id}`")),
                }
            }
        }
    }
    .into()
}

/// Resolves the crate that owns the editing traits for the deriving crate.
///
/// Engine components live in `ignit_ecs_bridge`. Applications commonly depend
/// only on `ignit`, which re-exports the bridge, so fall back to
/// `ignit::ecs_bridge` when the bridge is not a direct dependency.
fn support_path() -> proc_macro2::TokenStream {
    if let Ok(found) = crate_name("ignit_ecs_bridge") {
        return match found {
            FoundCrate::Itself => quote!(crate),
            FoundCrate::Name(name) => {
                let ident = Ident::new(&name, Span::call_site());
                quote!(::#ident)
            }
        };
    }

    if let Ok(found) = crate_name("ignit") {
        return match found {
            FoundCrate::Itself => quote!(crate::ecs_bridge),
            FoundCrate::Name(name) => {
                let ident = Ident::new(&name, Span::call_site());
                quote!(::#ident::ecs_bridge)
            }
        };
    }

    quote!(::ignit_ecs_bridge)
}

fn is_skipped(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("editable") {
            return false;
        }

        let mut skip = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("skip") {
                skip = true;
            }
            Ok(())
        });

        skip
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn generated_functions(expanded: proc_macro2::TokenStream) -> Vec<syn::ItemFn> {
        let file: syn::File = syn::parse2(expanded).expect("expansion parses as a file");

        file.items
            .into_iter()
            .filter_map(|item| match item {
                syn::Item::Fn(function) => Some(function),
                _ => None,
            })
            .collect()
    }

    fn function<'a>(functions: &'a [syn::ItemFn], name: &str) -> &'a syn::ItemFn {
        functions
            .iter()
            .find(|function| function.sig.ident == name)
            .unwrap_or_else(|| panic!("missing generated `{name}`"))
    }

    /// Returns the arguments of the entrypoint call inside a generated
    /// entrypoint body.
    fn entrypoint_call_args(function: &syn::ItemFn) -> Vec<syn::Expr> {
        function
            .block
            .stmts
            .iter()
            .find_map(|statement| {
                let syn::Stmt::Expr(syn::Expr::Call(call), _) = statement else {
                    return None;
                };
                let syn::Expr::Path(path) = &*call.func else {
                    return None;
                };
                path.path
                    .is_ident("entrypoint")
                    .then(|| call.args.iter().cloned().collect::<Vec<_>>())
            })
            .expect("generated entrypoint calls `entrypoint`")
    }

    #[test]
    fn entrypoint_without_extra_arguments_keeps_run_empty() {
        let expanded = expand_main(parse_quote! {
            pub fn entrypoint(event_loop: Result<EventLoop<()>, EventLoopError>) {}
        })
        .expect("expansion succeeds");

        let functions = generated_functions(expanded);
        let run = function(&functions, "run");

        assert!(run.sig.inputs.is_empty());
        assert_eq!(entrypoint_call_args(run).len(), 1);

        for platform in ["android_main", "ios_main"] {
            let generated = function(&functions, platform);
            assert_eq!(entrypoint_call_args(generated).len(), 1);
        }
    }

    #[test]
    fn extra_entrypoint_arguments_become_run_parameters() {
        let expanded = expand_main(parse_quote! {
            pub fn entrypoint(
                event_loop: Result<EventLoop<()>, EventLoopError>,
                options: Options,
                count: usize,
            ) {}
        })
        .expect("expansion succeeds");

        let functions = generated_functions(expanded);
        let run = function(&functions, "run");

        assert_eq!(run.sig.inputs.len(), 2);

        let parameters = run
            .sig
            .inputs
            .iter()
            .map(|argument| {
                let FnArg::Typed(pat_type) = argument else {
                    panic!("`run` should not take a receiver");
                };
                let Pat::Ident(pat_ident) = pat_type.pat.as_ref() else {
                    panic!("`run` parameters should bind identifiers");
                };

                (pat_ident.ident.to_string(), quote!(#pat_type).to_string())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            parameters,
            [
                ("options".to_string(), "options : Options".to_string()),
                ("count".to_string(), "count : usize".to_string()),
            ]
        );

        let arguments = entrypoint_call_args(run)
            .iter()
            .map(|argument| quote!(#argument).to_string())
            .collect::<Vec<_>>();
        assert_eq!(arguments, ["event_loop", "options", "count"]);
    }

    #[test]
    fn extra_arguments_are_defaulted_on_android_and_ios() {
        let expanded = expand_main(parse_quote! {
            pub fn entrypoint(
                event_loop: Result<EventLoop<()>, EventLoopError>,
                options: Options,
            ) {}
        })
        .expect("expansion succeeds");

        let functions = generated_functions(expanded);

        for platform in ["android_main", "ios_main"] {
            let generated = function(&functions, platform);
            let arguments = entrypoint_call_args(generated);

            assert_eq!(arguments.len(), 2);
            assert!(
                arguments
                    .iter()
                    .map(|argument| quote!(#argument).to_string())
                    .any(|argument| argument.contains("Default :: default")),
                "`{platform}` should default extra arguments"
            );
        }
    }

    #[test]
    fn entrypoint_requires_an_event_loop_parameter() {
        let error = expand_main(parse_quote! {
            pub fn entrypoint() {}
        })
        .expect_err("empty entrypoint signature is rejected");

        assert!(error.to_string().contains("event loop result"));
    }

    #[test]
    fn ref_bindings_are_rejected() {
        let error = expand_main(parse_quote! {
            pub fn entrypoint(event_loop: EventLoop, ref options: Options) {}
        })
        .expect_err("`ref` bindings are rejected");

        assert!(error.to_string().contains("`ref` bindings"));
    }

    #[test]
    fn non_identifier_bindings_are_rejected() {
        let error = expand_main(parse_quote! {
            pub fn entrypoint(event_loop: EventLoop, (a, b): (u8, u8)) {}
        })
        .expect_err("non-identifier bindings are rejected");

        assert!(error.to_string().contains("plain identifier"));
    }
}
