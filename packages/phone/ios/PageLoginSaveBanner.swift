import ArdiaBrowser
import UIKit

@MainActor
final class PageLoginSaveBanner: UIView {
  private let glass = UIVisualEffectView(effect: UIGlassEffect(style: .regular))
  private var onAction: ((Action) -> Void)?
  private var answered = false

  enum Action {
    case accept
    case never
    case dismiss
  }

  init(origin: String, username: String, updating: Bool, onAction: @escaping @MainActor (Action) -> Void) {
    self.onAction = onAction
    super.init(frame: .zero)
    accessibilityIdentifier = "passwordSaveBanner"
    layer.shadowColor = UIColor.black.cgColor
    layer.shadowOpacity = 0.14
    layer.shadowRadius = 16
    layer.shadowOffset = CGSize(width: 0, height: 6)

    glass.layer.cornerRadius = 26
    glass.layer.cornerCurve = .continuous
    glass.clipsToBounds = true
    glass.translatesAutoresizingMaskIntoConstraints = false
    addSubview(glass)
    NSLayoutConstraint.activate([
      glass.topAnchor.constraint(equalTo: topAnchor),
      glass.bottomAnchor.constraint(equalTo: bottomAnchor),
      glass.leadingAnchor.constraint(equalTo: leadingAnchor),
      glass.trailingAnchor.constraint(equalTo: trailingAnchor),
    ])

    let icon = UIImageView(image: UIImage(systemName: "key.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold)))
    icon.tintColor = .tintColor
    icon.setContentHuggingPriority(.required, for: .horizontal)
    icon.setContentCompressionResistancePriority(.required, for: .horizontal)

    let titleLabel = UILabel()
    titleLabel.text = updating ? String(localized: "Update Password?") : String(localized: "Save Password?")
    titleLabel.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: UIFont.systemFont(ofSize: 14, weight: .semibold))
    titleLabel.adjustsFontForContentSizeCategory = true
    titleLabel.textColor = .label
    titleLabel.numberOfLines = 1

    let displayUser = username.isEmpty ? String(localized: "No username") : username
    let displayHost = Self.shortHost(origin)
    let subtitleLabel = UILabel()
    subtitleLabel.text = "\(displayUser) · \(displayHost)"
    subtitleLabel.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: UIFont.systemFont(ofSize: 12, weight: .regular))
    subtitleLabel.adjustsFontForContentSizeCategory = true
    subtitleLabel.textColor = .secondaryLabel
    subtitleLabel.lineBreakMode = .byTruncatingMiddle
    subtitleLabel.numberOfLines = 1

    let textStack = UIStackView(arrangedSubviews: [titleLabel, subtitleLabel])
    textStack.axis = .vertical
    textStack.spacing = 1
    textStack.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

    var primaryConfig = UIButton.Configuration.filled()
    primaryConfig.cornerStyle = .capsule
    primaryConfig.title = updating ? String(localized: "Update") : String(localized: "Save")
    primaryConfig.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 13, bottom: 6, trailing: 13)
    primaryConfig.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
      var out = incoming
      out.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: UIFont.systemFont(ofSize: 13, weight: .semibold))
      return out
    }
    let primaryButton = UIButton(configuration: primaryConfig, primaryAction: UIAction { [weak self] _ in
      UIImpactFeedbackGenerator(style: .light).impactOccurred()
      self?.finish(.accept)
    })
    primaryButton.accessibilityIdentifier = "passwordSaveAccept"
    primaryButton.setContentHuggingPriority(.required, for: .horizontal)
    primaryButton.setContentCompressionResistancePriority(.required, for: .horizontal)

    var closeConfig = UIButton.Configuration.plain()
    closeConfig.image = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .bold))
    closeConfig.baseForegroundColor = .secondaryLabel
    closeConfig.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 6, bottom: 6, trailing: 6)
    let closeButton = UIButton(configuration: closeConfig, primaryAction: UIAction { [weak self] _ in
      self?.finish(.dismiss)
    })
    closeButton.accessibilityIdentifier = "passwordSaveDismiss"
    closeButton.accessibilityLabel = String(localized: "Not Now")
    closeButton.setContentHuggingPriority(.required, for: .horizontal)
    closeButton.setContentCompressionResistancePriority(.required, for: .horizontal)

    var controls: [UIView] = [primaryButton]
    if !updating {
      var moreConfig = UIButton.Configuration.plain()
      moreConfig.image = UIImage(systemName: "ellipsis", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold))
      moreConfig.baseForegroundColor = .secondaryLabel
      moreConfig.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 6, bottom: 6, trailing: 4)
      let moreButton = UIButton(configuration: moreConfig)
      moreButton.accessibilityIdentifier = "passwordSaveMore"
      moreButton.accessibilityLabel = String(localized: "More options")
      moreButton.showsMenuAsPrimaryAction = true
      moreButton.menu = UIMenu(children: [
        UIAction(title: String(localized: "Never for This Site"), image: UIImage(systemName: "hand.raised")) { [weak self] _ in
          self?.finish(.never)
        },
        UIAction(title: String(localized: "Not Now"), image: UIImage(systemName: "xmark")) { [weak self] _ in
          self?.finish(.dismiss)
        },
      ])
      moreButton.setContentHuggingPriority(.required, for: .horizontal)
      moreButton.setContentCompressionResistancePriority(.required, for: .horizontal)
      controls.append(moreButton)
    }
    controls.append(closeButton)

    let actionsStack = UIStackView(arrangedSubviews: controls)
    actionsStack.axis = .horizontal
    actionsStack.alignment = .center
    actionsStack.spacing = 2
    actionsStack.setContentHuggingPriority(.required, for: .horizontal)
    actionsStack.setContentCompressionResistancePriority(.required, for: .horizontal)

    let row = UIStackView(arrangedSubviews: [icon, textStack, actionsStack])
    row.axis = .horizontal
    row.alignment = .center
    row.spacing = 10
    row.translatesAutoresizingMaskIntoConstraints = false
    glass.contentView.addSubview(row)
    NSLayoutConstraint.activate([
      row.topAnchor.constraint(equalTo: glass.contentView.topAnchor, constant: 10),
      row.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor, constant: -10),
      row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 14),
      row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -8),
    ])

    let pan = UIPanGestureRecognizer(target: self, action: #selector(dragged(_:)))
    addGestureRecognizer(pan)
  }

  required init?(coder: NSCoder) { nil }

  func present(in host: PageView) {
    host.attachPasswordSaveBanner(self)
    alpha = 0
    transform = CGAffineTransform(translationX: 0, y: 14)
    UIView.animate(withDuration: 0.2, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
      self.alpha = 1
      self.transform = .identity
    }
  }

  func dismiss(animated: Bool) {
    onAction = nil
    answered = true
    guard superview != nil else { return }
    if !animated {
      removeFromSuperview()
      return
    }
    UIView.animate(withDuration: 0.14, delay: 0, options: [.curveEaseIn, .beginFromCurrentState]) {
      self.alpha = 0
      self.transform = CGAffineTransform(translationX: 0, y: 14)
    } completion: { _ in
      MainActor.assumeIsolated { self.removeFromSuperview() }
    }
  }

  private func finish(_ action: Action) {
    guard !answered else { return }
    answered = true
    let callback = onAction
    onAction = nil
    dismiss(animated: true)
    callback?(action)
  }

  @objc private func dragged(_ gesture: UIPanGestureRecognizer) {
    let dy = gesture.translation(in: self).y
    switch gesture.state {
    case .changed:
      let offset = dy > 0 ? dy : dy * 0.2
      transform = CGAffineTransform(translationX: 0, y: offset)
      alpha = max(0.35, 1 - max(0, dy) / 64)
    case .ended, .cancelled:
      let velocity = gesture.velocity(in: self).y
      if dy > 20 || velocity > 280 {
        finish(.dismiss)
      } else {
        UIView.animate(withDuration: 0.16, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
          self.transform = .identity
          self.alpha = 1
        }
      }
    default:
      break
    }
  }

  private static func shortHost(_ origin: String) -> String {
    guard let url = URL(string: origin), let host = url.host else { return origin }
    if let port = url.port { return "\(host):\(port)" }
    return host
  }
}

extension PageView {
  @MainActor
  func attachPasswordSaveBanner(_ banner: PageLoginSaveBanner) {
    passwordSaveBanner?.dismiss(animated: false)
    passwordSaveBanner = banner
    addSubview(banner)
    bringPasswordChromeToFront()
    layoutPasswordSaveBanner()
  }

  @MainActor
  func layoutPasswordSaveBanner() {
    guard let banner = passwordSaveBanner, banner.superview === self else { return }
    let targetWidth = min(max(0, bounds.width - KeyboardVisibilityRules.saveBannerHorizontalMargin * 2), KeyboardVisibilityRules.saveBannerMaxWidth)
    let fitting = banner.systemLayoutSizeFitting(
      CGSize(width: targetWidth, height: UIView.layoutFittingCompressedSize.height),
      withHorizontalFittingPriority: .required,
      verticalFittingPriority: .fittingSizeLevel
    )
    let screenFrame = PageEditingState.shared.keyboardScreenFrame
    let keyboardOverlap: CGFloat = (!screenFrame.isNull && !screenFrame.isEmpty && window != nil)
      ? KeyboardVisibilityRules.bottomOverlap(endFrameInView: convert(screenFrame, from: nil), viewBounds: bounds)
      : 0
    let frame = KeyboardVisibilityRules.saveBannerFrame(
      fittingHeight: fitting.height,
      viewBounds: bounds,
      keyboardOverlap: keyboardOverlap,
      safeBottom: safeAreaInsets.bottom,
      obscuredBottom: obscuredInsets.bottom,
      safeTop: safeAreaInsets.top
    )
    if banner.bounds.size != frame.size || banner.center != CGPoint(x: frame.midX, y: frame.midY) {
      banner.bounds = CGRect(origin: .zero, size: frame.size)
      banner.center = CGPoint(x: frame.midX, y: frame.midY)
    }
  }
}
