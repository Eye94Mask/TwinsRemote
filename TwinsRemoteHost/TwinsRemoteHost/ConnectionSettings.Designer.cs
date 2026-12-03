namespace TwinsRemoteHost
{
    partial class ConnectionSettings
    {
        /// <summary>
        /// Required designer variable.
        /// </summary>
        private System.ComponentModel.IContainer components = null;

        /// <summary>
        /// Clean up any resources being used.
        /// </summary>
        /// <param name="disposing">true if managed resources should be disposed; otherwise, false.</param>
        protected override void Dispose(bool disposing)
        {
            if (disposing && (components != null))
            {
                components.Dispose();
            }
            base.Dispose(disposing);
        }

        #region Windows Form Designer generated code

        /// <summary>
        /// Required method for Designer support - do not modify
        /// the contents of this method with the code editor.
        /// </summary>
        private void InitializeComponent()
        {
            backgroundWorker1 = new System.ComponentModel.BackgroundWorker();
            okButton = new Button();
            cancelButton1 = new Button();
            screenOptionFlowLayoutPanel = new FlowLayoutPanel();
            selectScreenLabel = new Label();
            controllerCautionLabel = new Label();
            fader1 = new NAudio.Gui.Fader();
            viGEmLinkLabel = new LinkLabel();
            controllerAllowedCheckBox = new CheckBox();
            allowedListLabel = new Label();
            SuspendLayout();
            // 
            // okButton
            // 
            okButton.Anchor = AnchorStyles.Bottom | AnchorStyles.Right;
            okButton.Font = new Font("メイリオ", 14F, FontStyle.Regular, GraphicsUnit.Point, 128);
            okButton.Location = new Point(772, 1334);
            okButton.Name = "okButton";
            okButton.Size = new Size(131, 52);
            okButton.TabIndex = 8;
            okButton.TabStop = false;
            okButton.Text = "OK";
            okButton.UseVisualStyleBackColor = true;
            okButton.Click += okButton_Click;
            // 
            // cancelButton1
            // 
            cancelButton1.Anchor = AnchorStyles.Bottom | AnchorStyles.Right;
            cancelButton1.Font = new Font("メイリオ", 14F, FontStyle.Regular, GraphicsUnit.Point, 128);
            cancelButton1.Location = new Point(621, 1334);
            cancelButton1.Name = "cancelButton1";
            cancelButton1.Size = new Size(131, 52);
            cancelButton1.TabIndex = 9;
            cancelButton1.TabStop = false;
            cancelButton1.Text = "Cancel";
            cancelButton1.UseVisualStyleBackColor = true;
            cancelButton1.Click += cancelButton1_Click;
            // 
            // screenOptionFlowLayoutPanel
            // 
            screenOptionFlowLayoutPanel.AutoScroll = true;
            screenOptionFlowLayoutPanel.Location = new Point(12, 568);
            screenOptionFlowLayoutPanel.Name = "screenOptionFlowLayoutPanel";
            screenOptionFlowLayoutPanel.Size = new Size(891, 724);
            screenOptionFlowLayoutPanel.TabIndex = 18;
            // 
            // selectScreenLabel
            // 
            selectScreenLabel.AutoSize = true;
            selectScreenLabel.Font = new Font("メイリオ", 14F, FontStyle.Regular, GraphicsUnit.Point, 128);
            selectScreenLabel.ImageAlign = ContentAlignment.MiddleRight;
            selectScreenLabel.Location = new Point(12, 523);
            selectScreenLabel.Name = "selectScreenLabel";
            selectScreenLabel.RightToLeft = RightToLeft.Yes;
            selectScreenLabel.Size = new Size(98, 42);
            selectScreenLabel.TabIndex = 19;
            selectScreenLabel.Text = "label1";
            selectScreenLabel.TextAlign = ContentAlignment.MiddleRight;
            // 
            // controllerCautionLabel
            // 
            controllerCautionLabel.AutoSize = true;
            controllerCautionLabel.Enabled = false;
            controllerCautionLabel.Font = new Font("メイリオ", 8F);
            controllerCautionLabel.ForeColor = Color.DarkOrange;
            controllerCautionLabel.Location = new Point(40, 140);
            controllerCautionLabel.Name = "controllerCautionLabel";
            controllerCautionLabel.Size = new Size(56, 24);
            controllerCautionLabel.TabIndex = 20;
            controllerCautionLabel.Text = "label1";
            controllerCautionLabel.Visible = false;
            // 
            // fader1
            // 
            fader1.Location = new Point(721, 1102);
            fader1.Maximum = 0;
            fader1.Minimum = 0;
            fader1.Name = "fader1";
            fader1.Orientation = Orientation.Horizontal;
            fader1.Size = new Size(8, 8);
            fader1.TabIndex = 21;
            fader1.Text = "fader1";
            fader1.Value = 0;
            // 
            // viGEmLinkLabel
            // 
            viGEmLinkLabel.AutoSize = true;
            viGEmLinkLabel.Enabled = false;
            viGEmLinkLabel.Font = new Font("Yu Gothic UI", 9F);
            viGEmLinkLabel.Location = new Point(40, 164);
            viGEmLinkLabel.Name = "viGEmLinkLabel";
            viGEmLinkLabel.Size = new Size(64, 25);
            viGEmLinkLabel.TabIndex = 22;
            viGEmLinkLabel.TabStop = true;
            viGEmLinkLabel.Text = "ViGEm";
            viGEmLinkLabel.Visible = false;
            viGEmLinkLabel.LinkClicked += viGEmLinkLabel_LinkClicked;
            // 
            // controllerAllowedCheckBox
            // 
            controllerAllowedCheckBox.AutoSize = true;
            controllerAllowedCheckBox.Checked = true;
            controllerAllowedCheckBox.CheckState = CheckState.Checked;
            controllerAllowedCheckBox.Font = new Font("メイリオ", 14F);
            controllerAllowedCheckBox.Location = new Point(17, 100);
            controllerAllowedCheckBox.Name = "controllerAllowedCheckBox";
            controllerAllowedCheckBox.Size = new Size(189, 46);
            controllerAllowedCheckBox.TabIndex = 23;
            controllerAllowedCheckBox.Text = "checkBox1";
            controllerAllowedCheckBox.UseVisualStyleBackColor = true;
            // 
            // allowedListLabel
            // 
            allowedListLabel.AutoSize = true;
            allowedListLabel.Font = new Font("メイリオ", 14F);
            allowedListLabel.Location = new Point(17, 20);
            allowedListLabel.Name = "allowedListLabel";
            allowedListLabel.Size = new Size(98, 42);
            allowedListLabel.TabIndex = 24;
            allowedListLabel.Text = "label1";
            // 
            // ConnectionSettings
            // 
            AutoScaleDimensions = new SizeF(10F, 25F);
            AutoScaleMode = AutoScaleMode.Font;
            ClientSize = new Size(915, 1398);
            Controls.Add(allowedListLabel);
            Controls.Add(controllerAllowedCheckBox);
            Controls.Add(viGEmLinkLabel);
            Controls.Add(fader1);
            Controls.Add(controllerCautionLabel);
            Controls.Add(selectScreenLabel);
            Controls.Add(cancelButton1);
            Controls.Add(okButton);
            Controls.Add(screenOptionFlowLayoutPanel);
            MinimumSize = new Size(937, 1454);
            Name = "ConnectionSettings";
            Text = "ConnectionSettings";
            ResumeLayout(false);
            PerformLayout();
        }

        #endregion
        private System.ComponentModel.BackgroundWorker backgroundWorker1;
        private Button okButton;
        private Button cancelButton1;
        private FlowLayoutPanel monitorsFlowLayoutPanel1;
        private FlowLayoutPanel screenOptionFlowLayoutPanel;
        private FlowLayoutPanel monitorsFlowLayoutPanel2;
        private Label selectScreenLabel;
        private Label controllerCautionLabel;
        private NAudio.Gui.Fader fader1;
        private LinkLabel viGEmLinkLabel;
        private CheckBox controllerAllowedCheckBox;
        private Label allowedListLabel;
    }
}