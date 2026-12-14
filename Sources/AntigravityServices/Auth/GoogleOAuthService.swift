import AntigravityCore
import Foundation

public struct OAuthTokenExchangeResponse: Codable, Sendable {
    public let accessToken: String
    public let expiresIn: Int64
    public let refreshToken: String?
    public let tokenType: String?
    public let idToken: String?
    public let scope: String?

    enum CodingKeys: String, CodingKey {
        case accessToken = "access_token"
        case expiresIn = "expires_in"
        case refreshToken = "refresh_token"
        case tokenType = "token_type"
        case idToken = "id_token"
        case scope
    }
}

public struct GoogleUserInfo: Codable, Sendable {
    public let id: String?
    public let email: String
    public let name: String?
    public let givenName: String?
    public let familyName: String?
    public let picture: String?

    enum CodingKeys: String, CodingKey {
        case id, email, name
        case givenName = "given_name"
        case familyName = "family_name"
        case picture
    }

    public var resolvedDisplayName: String? {
        if let n = name?.trimmingCharacters(in: .whitespacesAndNewlines), !n.isEmpty { return n }
        let combined = [givenName, familyName].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.joined(separator: " ")
        return combined.isEmpty ? nil : combined
    }
}

public enum GoogleOAuthError: Error, LocalizedError, Sendable {
    case invalidGrant(String)
    case permanentOAuthError(String, String)
    case transientError(Int?, String)
    case missingRefreshToken
    case invalidResponse(String)

    public var errorDescription: String? {
        switch self {
        case .invalidGrant(let msg): return "invalid_grant: \(msg)"
        case .permanentOAuthError(let code, let msg): return "\(code): \(msg)"
        case .transientError(let status, let msg): return "Transient OAuth error (\(status.map(String.init) ?? "network")): \(msg)"
        case .missingRefreshToken: return "Google OAuth response did not include a refresh_token"
        case .invalidResponse(let msg): return "Invalid OAuth response: \(msg)"
        }
    }
}

/// Google OAuth 2.0 service for `antigravity_enterprise` (7 scopes, 900s skew refresh, 500ms invalid_grant re-confirm, >30s transient fallback).
public final class GoogleOAuthService: Sendable {
    public static let clientKey = "antigravity_enterprise"
    public static let clientId = "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com"
    public static let clientSecret = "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"
    public static let authURL = "https://accounts.google.com/o/oauth2/v2/auth"
    public static let tokenURL = "https://oauth2.googleapis.com/token"
    public static let userInfoURL = "https://www.googleapis.com/oauth2/v2/userinfo"
    public static let userAgent = "vscode/1.X.X (Antigravity/4.3.0)"
    public static let refreshSkewSeconds: Int64 = 900

    public static let scopes: [String] = [
        "openid",
        "https://www.googleapis.com/auth/cloud-platform",
        "https://www.googleapis.com/auth/userinfo.email",
        "https://www.googleapis.com/auth/userinfo.profile",
        "https://www.googleapis.com/auth/cclog",
        "https://www.googleapis.com/auth/experimentsandconfigs",
        "https://www.googleapis.com/auth/aicode"
    ]

    public init() {}

    public func buildAuthorizationURL(redirectURI: String, state: String) -> URL {
        var comps = URLComponents(string: Self.authURL)!
        var items = [
            URLQueryItem(name: "client_id", value: Self.clientId),
            URLQueryItem(name: "redirect_uri", value: redirectURI),
            URLQueryItem(name: "response_type", value: "code"),
            URLQueryItem(name: "scope", value: Self.scopes.joined(separator: " ")),
            URLQueryItem(name: "access_type", value: "offline"),
            URLQueryItem(name: "prompt", value: "consent"),
            URLQueryItem(name: "include_granted_scopes", value: "true")
        ]
        if !state.isEmpty {
            items.append(URLQueryItem(name: "state", value: state))
        }
        comps.queryItems = items
        return comps.url!
    }

    public func exchangeCode(
        code: String,
        redirectURI: String,
        session: URLSession = .shared
    ) async throws -> OAuthTokenExchangeResponse {
        var req = URLRequest(url: URL(string: Self.tokenURL)!)
        req.httpMethod = "POST"
        req.timeoutInterval = 15
        req.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        req.setValue(Self.userAgent, forHTTPHeaderField: "User-Agent")
        req.httpBody = formEncode([
            ("client_id", Self.clientId),
            ("client_secret", Self.clientSecret),
            ("code", code),
            ("redirect_uri", redirectURI),
            ("grant_type", "authorization_code")
        ])

        let (data, resp) = try await session.data(for: req)
        return try decodeTokenResponse(data: data, response: resp)
    }

    public func refreshToken(
        _ refreshToken: String,
        session: URLSession = .shared
    ) async throws -> OAuthTokenExchangeResponse {
        do {
            return try await performRefreshRequest(refreshToken, session: session)
        } catch GoogleOAuthError.invalidGrant {
            // Backoff 500ms and re-confirm once before marking account disabled
            try? await Task.sleep(nanoseconds: 500_000_000)
            return try await performRefreshRequest(refreshToken, session: session)
        }
    }

    /// Ensure token is fresh (refreshing when <= 900s to expiry); on transient error, reuse existing access_token if > 30s left.
    public func ensureFreshToken(
        _ token: TokenData,
        now: Int64 = Int64(Date().timeIntervalSince1970),
        session: URLSession = .shared
    ) async throws -> TokenData {
        if !token.accessToken.isEmpty && token.expiryTimestamp > now + Self.refreshSkewSeconds {
            return token
        }
        guard !token.refreshToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw GoogleOAuthError.missingRefreshToken
        }
        do {
            let refreshed = try await refreshToken(token.refreshToken, session: session)
            var updated = token
            updated.accessToken = refreshed.accessToken
            updated.expiresIn = refreshed.expiresIn
            updated.expiryTimestamp = now + refreshed.expiresIn
            if let rt = refreshed.refreshToken, !rt.isEmpty { updated.refreshToken = rt }
            if let idt = refreshed.idToken, !idt.isEmpty { updated.idToken = idt }
            if let sc = refreshed.scope, !sc.isEmpty { updated.grantedScopes = sc }
            updated.oauthClientKey = Self.clientKey
            return updated
        } catch GoogleOAuthError.transientError {
            if !token.accessToken.isEmpty && token.expiryTimestamp > now + 30 {
                return token
            }
            throw GoogleOAuthError.transientError(nil, "Refresh failed and access token expired")
        }
    }

    public func fetchUserInfo(accessToken: String, session: URLSession = .shared) async throws -> GoogleUserInfo {
        var req = URLRequest(url: URL(string: Self.userInfoURL)!)
        req.httpMethod = "GET"
        req.timeoutInterval = 15
        req.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        let (data, resp) = try await session.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let body = String(decoding: data.prefix(512), as: UTF8.self)
            throw GoogleOAuthError.transientError(status, body)
        }
        return try JSONDecoder().decode(GoogleUserInfo.self, from: data)
    }

    /// Build a complete `Account` from a `refresh_token` by refreshing & fetching UserInfo.
    public func authenticateFromRefreshToken(
        _ refreshToken: String,
        session: URLSession = .shared
    ) async throws -> Account {
        let now = Int64(Date().timeIntervalSince1970)
        let exchanged = try await refreshTokenRequestWithInfo(refreshToken: refreshToken, session: session)
        let userInfo = try await fetchUserInfo(accessToken: exchanged.accessToken, session: session)
        let token = TokenData(
            accessToken: exchanged.accessToken,
            refreshToken: exchanged.refreshToken ?? refreshToken,
            expiresIn: exchanged.expiresIn,
            expiryTimestamp: now + exchanged.expiresIn,
            tokenType: exchanged.tokenType ?? "Bearer",
            idToken: exchanged.idToken,
            email: userInfo.email,
            sessionId: userInfo.id,
            oauthClientKey: Self.clientKey,
            grantedScopes: exchanged.scope
        )
        return Account(
            email: userInfo.email,
            name: userInfo.resolvedDisplayName,
            createdAt: now,
            lastUsed: now,
            pendingOAuth: false,
            token: token
        )
    }

    private func refreshTokenRequestWithInfo(refreshToken: String, session: URLSession) async throws -> OAuthTokenExchangeResponse {
        try await self.refreshToken(refreshToken, session: session)
    }

    private func performRefreshRequest(_ refreshToken: String, session: URLSession) async throws -> OAuthTokenExchangeResponse {
        var req = URLRequest(url: URL(string: Self.tokenURL)!)
        req.httpMethod = "POST"
        req.timeoutInterval = 15
        req.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        req.setValue(Self.userAgent, forHTTPHeaderField: "User-Agent")
        req.httpBody = formEncode([
            ("client_id", Self.clientId),
            ("client_secret", Self.clientSecret),
            ("refresh_token", refreshToken),
            ("grant_type", "refresh_token")
        ])

        do {
            let (data, resp) = try await session.data(for: req)
            return try decodeTokenResponse(data: data, response: resp)
        } catch let oauthErr as GoogleOAuthError {
            throw oauthErr
        } catch {
            throw GoogleOAuthError.transientError(nil, error.localizedDescription)
        }
    }

    private func decodeTokenResponse(data: Data, response: URLResponse) throws -> OAuthTokenExchangeResponse {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if (200..<300).contains(status) {
            return try JSONDecoder().decode(OAuthTokenExchangeResponse.self, from: data)
        }
        let bodyStr = String(decoding: data.prefix(1024), as: UTF8.self)
        if let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let errCode = (dict["error"] as? String)?.lowercased() {
            let desc = (dict["error_description"] as? String) ?? bodyStr
            if errCode == "invalid_grant" {
                throw GoogleOAuthError.invalidGrant(desc)
            }
            if ["invalid_client", "invalid_token", "access_denied"].contains(errCode) {
                throw GoogleOAuthError.permanentOAuthError(errCode, desc)
            }
        }
        if status == 408 || status == 429 || (500...599).contains(status) {
            throw GoogleOAuthError.transientError(status, bodyStr)
        }
        throw GoogleOAuthError.invalidResponse("HTTP \(status): \(bodyStr)")
    }

    private func formEncode(_ pairs: [(String, String)]) -> Data {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        let str = pairs.map { k, v in
            let ek = k.addingPercentEncoding(withAllowedCharacters: allowed) ?? k
            let ev = v.addingPercentEncoding(withAllowedCharacters: allowed) ?? v
            return "\(ek)=\(ev)"
        }.joined(separator: "&")
        return Data(str.utf8)
    }
}
