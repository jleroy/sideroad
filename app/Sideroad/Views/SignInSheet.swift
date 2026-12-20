import SwiftUI

/// Signs in to an Apple Account, then asks for the two-factor code if needed.
struct SignInSheet: View {
    @Environment(\.dismiss) private var dismiss
    let accounts: AccountsModel

    @State private var model = SignInModel()

    var body: some View {
        VStack(spacing: 0) {
            Group {
                if let request = model.twoFactorRequest {
                    TwoFactorForm(model: model, request: request)
                } else {
                    CredentialsForm(model: model)
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)
            .disabled(model.isWorking)

            Divider()
            HStack {
                if model.isWorking {
                    ProgressView()
                        .controlSize(.small)
                }
                Spacer()
                Button("Cancel", role: .cancel) {
                    model.cancel()
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                if model.twoFactorRequest != nil {
                    Button("Verify") {
                        model.submitCode()
                    }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!model.canSubmitCode)
                } else {
                    Button("Sign In") {
                        model.signIn(backend: accounts.backend) { account in
                            try accounts.didSignIn(account)
                            dismiss()
                        }
                    }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!model.canSignIn)
                }
            }
            .padding(20)
        }
        .frame(width: 420)
        .onAppear {
            model.email = accounts.signInEmail
        }
        .alert(
            model.presentedError?.title ?? "",
            isPresented: Binding(
                get: { model.presentedError != nil },
                set: { if !$0 { model.presentedError = nil } }
            ),
            presenting: model.presentedError
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
    }
}

private struct CredentialsForm: View {
    @Bindable var model: SignInModel
    @FocusState private var isEmailFocused: Bool

    var body: some View {
        Form {
            Section {
                TextField("Email or Phone Number", text: $model.email, prompt: Text("Required"))
                    .textContentType(.username)
                    .focused($isEmailFocused)
                SecureField("Password", text: $model.password, prompt: Text("Required"))
                    .textContentType(.password)
            } header: {
                SheetHeader(
                    title: "Sign In to Your Apple Account",
                    message: "Sideroad uses your Apple Account to sign apps with its development certificate. Your sign-in information is only sent to Apple."
                )
            }
        }
        .onAppear { isEmailFocused = true }
    }
}

private struct TwoFactorForm: View {
    @Bindable var model: SignInModel
    let request: TwoFactorPromptInfo
    @FocusState private var isCodeFocused: Bool

    var body: some View {
        Form {
            Section {
                TextField("Code", text: $model.code, prompt: Text("6 digits"))
                    .textContentType(.oneTimeCode)
                    .focused($isCodeFocused)
                if !request.phoneNumbers.isEmpty {
                    LabeledContent("Didn’t get a code?") {
                        if request.phoneNumbers.count == 1, let number = request.phoneNumbers.first {
                            Button("Send Code by SMS") {
                                model.sendSMS(to: number)
                            }
                        } else {
                            Menu("Send Code by SMS") {
                                ForEach(request.phoneNumbers, id: \.id) { number in
                                    Button("Number ending in \(number.lastDigits)") {
                                        model.sendSMS(to: number)
                                    }
                                }
                            }
                            .fixedSize()
                        }
                    }
                }
            } header: {
                SheetHeader(
                    title: "Enter the Verification Code",
                    message: message
                )
            }
        }
        .onAppear { isCodeFocused = true }
    }

    private var message: LocalizedStringKey {
        switch (request.incorrectCode, request.bySms) {
        case (false, true):
            "Enter the code sent by SMS to your phone number."
        case (false, false):
            "Enter the code shown on your other Apple devices."
        case (true, true):
            "The code is incorrect. Enter the code sent by SMS to your phone number."
        case (true, false):
            "The code is incorrect. Enter the code shown on your other Apple devices."
        }
    }
}

/// Title and explanation at the top of a sheet.
struct SheetHeader<Accessory: View>: View {
    let title: LocalizedStringKey
    let message: LocalizedStringKey
    /// Shown in front of the title, such as a refresh button.
    @ViewBuilder let accessory: Accessory

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title)
                    .font(.headline)
                    .foregroundStyle(.primary)
                Spacer()
                accessory
            }
            Text(message)
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.bottom, 8)
    }
}

extension SheetHeader where Accessory == EmptyView {
    init(title: LocalizedStringKey, message: LocalizedStringKey) {
        self.init(title: title, message: message) { EmptyView() }
    }
}

/// Sign-in in progress, and the two-factor code asked by Rust.
@MainActor
@Observable
private final class SignInModel {
    var email = ""
    var password = ""
    var code = ""
    /// The two-factor code is asked.
    private(set) var twoFactorRequest: TwoFactorPromptInfo?
    private(set) var isWorking = false
    var presentedError: PresentedError?

    private var codeContinuation: CheckedContinuation<TwoFactorAnswer, Never>?
    private var task: Task<Void, Never>?

    var canSignIn: Bool {
        !isWorking && !email.trimmingCharacters(in: .whitespaces).isEmpty && !password.isEmpty
    }

    var canSubmitCode: Bool {
        !isWorking && code.filter(\.isNumber).count == 6
    }

    func signIn(
        backend: Backend,
        completion: @escaping (SignedInAccount) throws -> Void
    ) {
        guard canSignIn else { return }
        isWorking = true
        let email = email.trimmingCharacters(in: .whitespaces)
        let password = password
        task = Task {
            defer {
                isWorking = false
                twoFactorRequest = nil
                task = nil
            }
            do {
                let account = try await backend.signIn(
                    email: email,
                    password: password,
                    prompt: TwoFactorForwarder(model: self)
                )
                try completion(account)
            } catch SideroadError.Cancelled {
            } catch SideroadError.AppleAuthentication(_, let message) {
                // Apple explains its own errors: no suggestion is needed.
                presentedError = PresentedError(
                    title: String(localized: "You couldn’t be signed in."),
                    message: message
                )
            } catch let error as SideroadError where error.explainsItself {
                // The message already says what to do.
                presentedError = PresentedError(
                    title: String(localized: "You couldn’t be signed in."),
                    error: error
                )
            } catch {
                presentedError = PresentedError(
                    title: String(localized: "You couldn’t be signed in."),
                    error: error,
                    suggestion: String(localized: "If your email and password are correct, reset the Anisette data in Settings > Advanced, then try again.")
                )
            }
        }
    }

    fileprivate func requestCode(_ info: TwoFactorPromptInfo) async -> TwoFactorAnswer {
        await withCheckedContinuation { continuation in
            codeContinuation = continuation
            code = ""
            twoFactorRequest = info
            isWorking = false
        }
    }

    func submitCode() {
        guard canSubmitCode else { return }
        answer(.code(code: code.filter(\.isNumber)))
    }

    func sendSMS(to number: TrustedPhoneNumber) {
        answer(.sendSms(phoneNumberId: number.id))
    }

    /// Stops signing in.
    func cancel() {
        answer(.cancel)
        task?.cancel()
    }

    private func answer(_ answer: TwoFactorAnswer) {
        guard let continuation = codeContinuation else { return }
        codeContinuation = nil
        isWorking = true
        continuation.resume(returning: answer)
    }
}

private final class TwoFactorForwarder: TwoFactorPrompt {
    private let model: SignInModel

    init(model: SignInModel) {
        self.model = model
    }

    func requestCode(info: TwoFactorPromptInfo) async -> TwoFactorAnswer {
        await model.requestCode(info)
    }
}

private extension SideroadError {
    /// Whether the message says what to do, without suggesting to reset the
    /// Anisette data.
    var explainsItself: Bool {
        switch self {
        case .AnisetteServerUnreachable, .AppleServersUnreachable,
             .IncorrectPassword, .IncorrectCredentials, .AccountLocked,
             .AnisetteRejected,
             .AppleUnavailable, .UnsupportedSignInStep:
            true
        default:
            false
        }
    }
}
